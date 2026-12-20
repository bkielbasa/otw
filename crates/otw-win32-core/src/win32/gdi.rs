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

pub mod mirror;
pub mod mixed;
pub mod printer;
pub mod rtlrun;
pub mod scaled;
pub mod screen;

use crate::{
    kernel::pe::ImportName,
    win32::gfx::{
        self, colorref_to_rgb, rgb_to_colorref, BlitParams, Fill, FontFace, MonoColors,
        PatternPixel, Rect, Region, Rgb, Stroke, Surface, Target,
    },
    win32::gradient,
    win32::{gdipen, name_of, read_cstr, write_cstr, ApiContext, ApiOutcome, GuestMemory, SharedState},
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

/// Windows 95 default system colours, as `0x00RRGGBB`.
pub fn sys_color(index: u32) -> Rgb {
    use crate::win32::theme;
    // OTW's look (`theme`: dark or light, the user's choice) for what the
    // system draws (captions, frames, menus, scroll bars); window and
    // button faces stay light, as programs draw
    // on them in black by default. The tooltip colours stay Windows' own
    // (black on pale yellow): programs draw content on them, e.g. ILSpy's
    // Light theme gives its whole text view WPF's SystemColors.InfoColor
    // with its syntax colours on top, unreadable on a dark one (#469).
    // OTW's own tooltips use the theme's colours directly. With high
    // contrast on (#553), Windows' "High Contrast Black" whole.
    if crate::win32::access::high_contrast() {
        return crate::win32::access::HIGH_CONTRAST_COLOURS.get(index as usize).copied().unwrap_or(0);
    }
    match index {
        0 => theme::scroll_track(),           // COLOR_SCROLLBAR
        1 => theme::desktop(),                // COLOR_BACKGROUND
        2 => theme::caption_active(),         // COLOR_ACTIVECAPTION
        3 => theme::caption_inactive(),       // COLOR_INACTIVECAPTION
        4 => theme::surface(),                // COLOR_MENU
        5 => 0xFFFFFF,                      // COLOR_WINDOW
        6 => 0x646464,                      // COLOR_WINDOWFRAME
        7 => theme::text(),                   // COLOR_MENUTEXT
        8 => 0x000000,                      // COLOR_WINDOWTEXT
        9 => theme::caption_text_active(),    // COLOR_CAPTIONTEXT
        10 => theme::caption_active(),        // COLOR_ACTIVEBORDER
        11 => theme::caption_inactive(),      // COLOR_INACTIVEBORDER
        12 => theme::raised(),                // COLOR_APPWORKSPACE
        13 => 0x0078D7,                     // COLOR_HIGHLIGHT
        14 => 0xFFFFFF,                     // COLOR_HIGHLIGHTTEXT
        15 => 0xF0F0F0,                     // COLOR_BTNFACE
        16 => 0xA0A0A0,                     // COLOR_BTNSHADOW
        17 => 0x6D6D6D,                     // COLOR_GRAYTEXT
        18 => 0x000000,                     // COLOR_BTNTEXT
        19 => theme::caption_text_inactive(), // COLOR_INACTIVECAPTIONTEXT
        20 => 0xFFFFFF,                     // COLOR_BTNHIGHLIGHT
        21 => 0x696969,                     // COLOR_3DDKSHADOW
        22 => 0xE3E3E3,                     // COLOR_3DLIGHT
        23 => 0x000000,                     // COLOR_INFOTEXT
        24 => 0xFFFFE1,                     // COLOR_INFOBK
        26 => 0x0066CC,                     // COLOR_HOTLIGHT
        27 => theme::caption_active(),        // COLOR_GRADIENTACTIVECAPTION
        28 => theme::caption_inactive(),      // COLOR_GRADIENTINACTIVECAPTION
        29 => theme::menu_hot(),              // COLOR_MENUHILIGHT
        30 => theme::surface(),               // COLOR_MENUBAR
        _ => 0xF0F0F0,
    }
}

/// The twenty static colours of the Windows default palette.
pub fn default_palette() -> Vec<Rgb> {
    vec![
        0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xC0C0C0, 0xC0DCC0,
        0xA6CAF0, 0xFFFBF0, 0xA0A0A4, 0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF,
        0x00FFFF, 0xFFFFFF,
    ]
}

/// 256-entry palette used when the guest asks for 8-bit DIBs of a true-colour
/// bitmap: the static colours, a 6x6x6 cube and a grey ramp.
fn halftone_palette() -> Vec<Rgb> {
    let statics = default_palette();
    let mut palette = Vec::with_capacity(256);
    palette.extend_from_slice(&statics[..10]);
    for r in 0..6u32 {
        for g in 0..6u32 {
            for b in 0..6u32 {
                palette.push((r * 51) << 16 | (g * 51) << 8 | b * 51);
            }
        }
    }
    while palette.len() < 246 {
        let level = ((palette.len() - 226) as u32 * 255 / 20) & 0xFF;
        palette.push(level << 16 | level << 8 | level);
    }
    palette.extend_from_slice(&statics[10..]);
    palette
}

/// The sixteen VGA colours used for 4-bit DIBs.
fn vga_palette() -> Vec<Rgb> {
    vec![
        0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0x808080, 0xC0C0C0,
        0xFF0000, 0x00FF00, 0xFFFF00, 0x0000FF, 0xFF00FF, 0x00FFFF, 0xFFFFFF,
    ]
}

fn nearest_index(palette: &[Rgb], color: Rgb) -> usize {
    let (r, g, b) = (
        (color >> 16) as i32 & 0xFF,
        (color >> 8) as i32 & 0xFF,
        color as i32 & 0xFF,
    );
    let mut best = 0;
    let mut best_distance = i32::MAX;
    for (index, entry) in palette.iter().enumerate() {
        let (er, eg, eb) = (
            (*entry >> 16) as i32 & 0xFF,
            (*entry >> 8) as i32 & 0xFF,
            *entry as i32 & 0xFF,
        );
        let distance = (r - er) * (r - er) + (g - eg) * (g - eg) + (b - eb) * (b - eb);
        if distance < best_distance {
            best_distance = distance;
            best = index;
            if distance == 0 {
                break;
            }
        }
    }
    best
}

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

#[derive(Clone, Debug)]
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
    pub face: Vec<u8>,
}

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
            face: face.to_vec(),
        }
    }

    /// Cell height in pixels, following the Win32 sign convention: negative
    /// heights are character heights (excluding internal leading).
    pub fn cell_height(&self) -> i32 {
        match self.height {
            0 => 13,
            h if h < 0 => ((-h) as f32 * 1.2).round() as i32,
            h => h,
        }
    }

    /// The bitmap face GDI draws this font with: the System font's own
    /// face for "System" (it has one size, 16 pixels at 96 dpi, which
    /// Windows' font mapper picks for any height up to it), else the face
    /// nearest its cell height and weight.
    pub fn face(&self) -> &'static FontFace {
        if self.face.eq_ignore_ascii_case(b"System") && self.cell_height() <= 16 {
            return gfx::system_face();
        }
        gfx::pick_face(self.cell_height(), self.weight >= 600)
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
            compat_shapes: false,
            world: IDENTITY,
            dc_brush_color: 0xFFFFFF,
            dc_pen_color: 0,
            miter_limit: 10.0,
            layout: 0,
            layout_width: 0,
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
    /// at 1.25 or 0.75 times 1 (#1032, #1036).
    pub fn pen_size(&self, width: i32) -> (i32, i32) {
        let (sx, sy) = self.pen_scale();
        let size = |s: f64| ((width as f64 * s + 0.5).floor() as i32).max(1);
        (size(sx), size(sy))
    }

    /// Half a pen's device width and height in sixteenths of a pixel,
    /// rounded half up, at least half a pixel: a pen of 16 under a world
    /// scale of 41/128 has 41 (#1081).
    pub fn pen_radius(&self, width: i32) -> (i32, i32) {
        let (sx, sy) = self.pen_scale();
        let r = |s: f64| ((width as f64 * s * 8.0 + 0.5).floor() as i32).max(8);
        (r(sx), r(sy))
    }

    /// How much the world transform and the mapping stretch a pen across
    /// and down.
    fn pen_scale(&self) -> (f64, f64) {
        let w = &self.world;
        let (mut sx, mut sy) = ((w[0] as f64).hypot(w[1] as f64), (w[2] as f64).hypot(w[3] as f64));
        if self.map_mode != 1 && self.window_ext.0 != 0 && self.window_ext.1 != 0 {
            sx *= (self.viewport_ext.0 as f64 / self.window_ext.0 as f64).abs();
            sy *= (self.viewport_ext.1 as f64 / self.window_ext.1 as f64).abs();
        }
        (sx, sy)
    }

    /// Logical to device-relative coordinates without rounding: the
    /// world transform, then the mapping.
    pub fn lp_to_dp_exact(&self, x: i32, y: i32) -> (f64, f64) {
        // The transform's floats, multiplied out in double precision
        // (measured, caps1081-world: a pen's outline under 48/31 by 24/23
        // is where the double products put it, not the float ones).
        let w = self.world.map(f64::from);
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
        let sx = vx * 1000 / wx;
        let sy = vy * 1000 / wy;
        if sx < sy {
            let value = (wy * sx / 1000) as i32;
            self.viewport_ext.1 = if self.viewport_ext.1 < 0 {
                -value
            } else {
                value
            };
        } else if sy < sx {
            let value = (wx * sy / 1000) as i32;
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
}

/// Host state behind every GDI handle.
#[derive(Debug)]
pub struct GdiState {
    pub objects: HashMap<u32, GdiObject>,
    pub dcs: HashMap<u32, Dc>,
    next: u32,
    /// Backing surfaces of top-level windows, keyed by HWND.
    pub surfaces: HashMap<u32, Surface>,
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
    /// Metafile DCs' recordings, by HDC (`emfdc`).
    pub emf: HashMap<u32, crate::win32::emfdc::Recorder>,
    /// Metafiles being played, by the guest address of their handle
    /// table (`emfdc`).
    pub emf_play: HashMap<u32, crate::win32::emfdc::Playback>,
    /// The printer's DCs and the page each was made for (#644).
    pub printers: HashMap<u32, printer::Page>,
    /// Windows metafile DCs' recordings, by HDC (`wmf`).
    pub wmf: HashMap<u32, crate::win32::wmf::Recorder>,
}

/// A window's last OpenGL frame, kept beside its top-level window's
/// surface rather than copied into it (#214): SwapBuffers of a 1080p
/// video copied 8 MB into the surface with the process's lock held, 100
/// ms of each 5 seconds of vlc.exe's. The frame is copied into a buffer
/// of the layer's own with the lock given up (`back`, lent out while it
/// is), then made the one shown (`front`) with it. The desktop and the
/// screenshots draw `front` over the surface; a call that reads the
/// window's pixels, or draws on the GL window itself, puts it into the
/// surface first (`flatten_layer`).
///
/// A frame another process drew for a window of this one (Firefox's GPU
/// process for its compositor window, a child of a browser window, #206)
/// is a layer too (`hosted`, #266): the child is above its parent, so
/// what the parent draws stays under it, as on Windows.
#[derive(Debug, Default)]
pub struct GlLayer {
    /// The window whose DC it was drawn through (for a hosted frame: the
    /// window of ours the other process's window is a child of).
    pub window: u32,
    /// Another process's window whose frame this is (0: drawn here).
    pub hosted: u32,
    /// Where it is on the top-level window's surface, and where it shows.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub clip: Region,
    /// 0x00RRGGBB, top row first (0xAARRGGBB, premultiplied, with
    /// `alpha`). Shared: the desktop keeps the frame it shows (`shot`)
    /// while it draws it, without the process's lock (#219).
    pub front: std::sync::Arc<Vec<u32>>,
    back: Option<Vec<u32>>,
    /// The frame's top byte is its alpha (a DirectComposition picture of
    /// another process): a see-through window is composed with it (#288).
    pub alpha: bool,
    /// With `alpha`, some of its pixels are not opaque: it is composed
    /// over its window's own pixels, in any window (#338), as the DWM
    /// composes a child's DirectComposition visual over its parent.
    pub translucent: bool,
}

impl GlLayer {
    /// Draw it onto `surface` (its top-level window's), or at `(ox, oy)`
    /// of a bigger one (the screen's), inside `within` (the window's
    /// surface's bounds, which may have shrunk since the frame).
    pub fn draw_on(&self, surface: &mut Surface, ox: i32, oy: i32, within: Rect) {
        self.shot(within).draw_on(surface, ox, oy, &Region::empty());
    }

    /// What it shows inside `within` (its top-level window's surface's
    /// bounds): its frame (shared, not copied), and where on the surface.
    pub fn shot(&self, within: Rect) -> LayerShot {
        let dest = Rect::new(self.x, self.y, self.x + self.width, self.y + self.height);
        LayerShot {
            pixels: self.front.clone(),
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            region: self.clip.intersect_rect(&dest.intersect(&within)),
            alpha: self.alpha,
            translucent: self.translucent,
        }
    }
}

/// A GL layer's frame as the desktop shows it (`GlLayer::shot`): taken
/// with the program's lock, drawn without it (#219). Composing VLC's 1080p
/// window drew the 8 MB layer with vlc.exe's lock held, 30 times a second.
#[derive(Clone, Debug)]
pub struct LayerShot {
    pixels: std::sync::Arc<Vec<u32>>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    /// Where it shows, on its top-level window's surface.
    pub region: Region,
    /// Its top byte is its alpha, premultiplied.
    alpha: bool,
    /// Some of its pixels are not opaque: composed over what is under it.
    translucent: bool,
}

impl LayerShot {
    /// Draw it at `(ox, oy)` of `surface` (the top-level window's place on
    /// it), except where `hidden` (in `surface`'s coordinates: windows in
    /// front of it).
    pub fn draw_on(&self, surface: &mut Surface, ox: i32, oy: i32, hidden: &Region) {
        if self.pixels.len() < (self.width.max(0) as usize) * (self.height.max(0) as usize) {
            return;
        }
        let mut clip = self.region.clone();
        clip.offset(ox, oy);
        let clip = clip.subtract(hidden);
        if self.translucent {
            // Over the window's own pixels, put there by compose_window
            // (#338).
            crate::win32::see_through::blend_frame(surface, &clip, self.x + ox, self.y + oy, self.width, self.height, &self.pixels, true, &crate::win32::see_through::Look::Opaque);
            return;
        }
        copy_frame(surface, &clip, self.x + ox, self.y + oy, self.width, self.height, &self.pixels, self.alpha);
    }

    /// What shows at (x, y) of its top-level window's surface, whose own
    /// pixel there is `under`: the layer's where it shows (over `under`
    /// where it is not opaque), else `under`.
    fn over(&self, x: i32, y: i32, under: Rgb) -> Rgb {
        let (lx, ly) = (x - self.x, y - self.y);
        let pixel = (lx >= 0 && ly >= 0 && lx < self.width && ly < self.height && self.region.contains(x, y)).then(|| self.pixels.get((ly * self.width + lx) as usize)).flatten();
        match pixel {
            None => under & 0xFF_FFFF,
            Some(&pixel) if !self.translucent => pixel & 0xFF_FFFF,
            // (Premultiplied: its own part is in its colours already.)
            Some(&pixel) => {
                let keep = 255 - (pixel >> 24);
                let part = |shift: u32| (((pixel >> shift) & 0xFF) + ((under >> shift) & 0xFF) * keep / 255).min(255) << shift;
                part(16) | part(8) | part(0)
            }
        }
    }

    /// Compose it at `(ox, oy)` of `frame` (the window's place) over what
    /// is there, as a see-through window's (`look`, #288) layer.
    pub fn blend_on(&self, frame: &mut Surface, ox: i32, oy: i32, look: &crate::win32::see_through::Look) {
        let mut clip = self.region.clone();
        clip.offset(ox, oy);
        crate::win32::see_through::blend_frame(frame, &clip, self.x + ox, self.y + oy, self.width, self.height, &self.pixels, self.alpha, look);
    }
}

/// Compose top-level window `top`'s surface at `(x, y)` of `frame` (the
/// screen's), as the desktop does with the program's lock held. Where its
/// GL layer shows, the surface is not copied (the layer covers it), and
/// the layer is given back (`LayerShot`) to be drawn once the lock is
/// given up (#219). With `with_layer` false (a window washed out as not
/// responding next) the layer is drawn here, over the surface.
///
/// A window region (`SetWindowRgn`, #259) clips both: the surface is
/// copied, and the layer shows, only inside it.
///
/// A window that shows what is behind it (layered, or a sheet of DWM
/// glass: [`see_through`](crate::win32::see_through), #288) is blended over
/// what `frame` has there, its layer with it: what is behind it must be
/// in `frame` already ([`see_through()`] tells the desktop so).
pub fn compose_window(shared: &SharedState, top: u32, frame: &mut Surface, x: i32, y: i32, with_layer: bool) -> Option<LayerShot> {
    let surface = shared.gdi.surfaces.get(&top)?;
    shoot_window(shared, top)?.compose(surface, frame, x, y, with_layer)
}

/// What composing top-level window `top` needs besides its surface's
/// pixels, taken with the program's lock held: how it is composed, its
/// window region and its layer. The desktop composes it later, without
/// the lock, from its own copy of the surface (#277). None without a
/// surface.
pub fn shoot_window(shared: &SharedState, top: u32) -> Option<WindowShot> {
    shoot_window_at(shared, top, crate::win32::caret::now_us())
}

/// [`shoot_window`] at `now_us` (`caret::now_us`'s clock): the caret
/// shows in it or not by its blink then (#630).
pub fn shoot_window_at(shared: &SharedState, top: u32, now_us: u64) -> Option<WindowShot> {
    let surface = shared.gdi.surfaces.get(&top)?;
    // (Its window region and its frame's invisible border, #896.)
    let shape = shared.gui.window(top).and_then(|window| crate::win32::user::shown_shape(window, surface.width, surface.height));
    let mut look = shared.gui.window(top).map_or(crate::win32::see_through::Look::Opaque, crate::win32::see_through::look);
    if let crate::win32::see_through::Look::Glass { backdrop: Some(colour), .. } = &mut look {
        // (The frame's colour as it is drawn: active or not.)
        *colour = crate::win32::theme::caption(shared.gui.active_hwnd == top);
    }
    let layer = shown_layer(shared, top).map(|layer| {
        let mut shot = layer.shot(surface.bounds());
        if let Some(region) = &shape {
            shot.region = shot.region.intersect(region);
        }
        shot
    });
    let (caret, caret_due) = crate::win32::caret::shoot(&shared.gui, top, now_us);
    Some(WindowShot { look, shape, layer, caret, caret_due })
}

/// A top-level window as [`shoot_window`] took it, to compose with its
/// surface's pixels ([`WindowShot::compose`]).
#[derive(Clone, Debug)]
pub struct WindowShot {
    look: crate::win32::see_through::Look,
    /// Its window region (SetWindowRgn), in its surface's coordinates.
    shape: Option<Region>,
    layer: Option<LayerShot>,
    /// The system caret, when it is in this window and in its blink's on
    /// phase (#630).
    caret: Option<crate::win32::caret::Shot>,
    /// When the caret in it next blinks (None: none shows, or it does not
    /// blink).
    caret_due: Option<u64>,
}

impl WindowShot {
    /// When the frame should be composed again for the caret's blink
    /// (`caret::now_us`'s clock).
    pub fn caret_due(&self) -> Option<u64> {
        self.caret_due
    }

    /// Whether it shows what is behind it (as [`see_through()`]).
    pub fn shows_behind(&self) -> bool {
        self.look.shows_behind()
    }

    /// What the window shows at (x, y) of its surface, whose pixel there
    /// (or the desktop's copy's) is `under`: its layer's where one shows.
    /// A video's frame and a GL scene are layers over the surface, not in
    /// it, and the desktop's copy leaves out what an opaque layer covers:
    /// a small picture of the window (Alt+Tab's, #870) is made of both.
    pub fn pixel(&self, x: i32, y: i32, under: Rgb) -> Rgb {
        match &self.layer {
            Some(layer) => layer.over(x, y, under),
            None => under & 0xFF_FFFF,
        }
    }

    /// The part of a surface with `bounds` that [`compose`](Self::compose)
    /// reads: the surface inside its window region, less what an opaque
    /// layer covers when the layer is drawn over it (`with_layer`). VLC's
    /// window surface under its video is never shown (#277).
    pub fn reads(&self, bounds: Rect, with_layer: bool) -> Region {
        let whole = match &self.shape {
            Some(region) => region.intersect_rect(&bounds),
            None => Region::from_rect(bounds),
        };
        match &self.layer {
            Some(shot) if with_layer && self.look.is_opaque() && !shot.translucent => whole.subtract(&shot.region),
            _ => whole,
        }
    }

    /// Compose it with `surface` (its pixels: the window's surface, or
    /// the desktop's copy of it) at `(x, y)` of `frame`, as
    /// [`compose_window`].
    pub fn compose(self, surface: &Surface, frame: &mut Surface, x: i32, y: i32, with_layer: bool) -> Option<LayerShot> {
        let WindowShot { look, shape, layer, caret, .. } = self;
        let whole = match &shape {
            Some(region) => region.intersect_rect(&surface.bounds()),
            None => Region::from_rect(surface.bounds()),
        };
        // The caret, XORed over what the window shows (#630).
        let draw_caret = |frame: &mut Surface| {
            if let Some(caret) = &caret {
                caret.draw_on(frame, x, y);
            }
        };
        if !look.is_opaque() {
            crate::win32::see_through::blend_surface(frame, surface, x, y, &whole, &look);
            if let Some(shot) = layer {
                shot.blend_on(frame, x, y, &look);
            }
            draw_caret(frame);
            return None;
        }
        let Some(shot) = layer else {
            blit_surface(frame, surface, x, y, &whole);
            draw_caret(frame);
            return None;
        };
        if !with_layer {
            blit_surface(frame, surface, x, y, &whole);
            shot.draw_on(frame, x, y, &Region::empty());
            draw_caret(frame);
            return None;
        }
        // (A translucent layer goes over the surface: all of it is copied.)
        let under = if shot.translucent { whole } else { whole.subtract(&shot.region) };
        blit_surface(frame, surface, x, y, &under);
        draw_caret(frame);
        Some(shot)
    }
}

/// How long the desktop keeps a copy of a window surface at most before
/// it copies the surface again, whatever the program says (a change no
/// one told it of shows within this, as it did before #277).
pub const SURFACE_COPY_US: u64 = 1_000_000;

/// The desktop's copies of the programs' top-level window surfaces
/// (#277). The desktop composes each frame from these without the
/// programs' locks; with a program's lock held it only copies a surface
/// that changed since (the program's [`drawn`](crate::win32::GuiState::drawn)
/// count moved, the surface's size or format changed, or the copy is
/// [`SURFACE_COPY_US`] old). A GL or hosted layer changing does not move
/// the count: VLC's window surface, under the video's layer, is copied
/// once, not 30 times a second.
#[derive(Default)]
pub struct SurfaceCopies {
    copies: HashMap<(u64, u32), SurfaceCopy>,
    /// Surfaces copied, and copies used as they were, since the last
    /// [`take_counts`](Self::take_counts) (OTW_PROFILE).
    copied: u64,
    kept: u64,
}

struct SurfaceCopy {
    /// The program's `drawn` count when copied.
    drawn: u64,
    /// When copied (microseconds).
    at_us: u64,
    /// Updated since the last sweep.
    seen: bool,
    /// The part of the surface copied (as `WindowShot::reads`): the rest
    /// of `surface` is not the window's.
    valid: Region,
    surface: Surface,
}

impl SurfaceCopies {
    /// Bring the copy of program `program`'s window `hwnd` up to date
    /// with its `surface` (`drawn`: the program's count of changes, now
    /// `now_us`) where the frame reads it (`reads`, as
    /// [`WindowShot::reads`]), with the program's lock held. Whether it
    /// copied.
    pub fn update(&mut self, program: u64, hwnd: u32, drawn: u64, now_us: u64, surface: &Surface, reads: &Region) -> bool {
        let format = |s: &Surface| (s.width, s.height, s.bits_per_pixel, s.alpha);
        let copy = self.copies.entry((program, hwnd)).or_insert_with(|| SurfaceCopy {
            drawn: drawn.wrapping_sub(1),
            at_us: now_us,
            seen: true,
            valid: Region::empty(),
            surface: Surface::new(0, 0, 24),
        });
        copy.seen = true;
        let fresh = copy.drawn == drawn
            && now_us.saturating_sub(copy.at_us) < SURFACE_COPY_US
            && format(&copy.surface) == format(surface)
            && reads.subtract(&copy.valid).is_empty();
        if fresh {
            self.kept += 1;
            return false;
        }
        if format(&copy.surface) != format(surface) {
            copy.surface = Surface { pixels: vec![0; surface.pixels.len()], drawn: None, ..Surface::new(0, 0, surface.bits_per_pixel) };
            (copy.surface.width, copy.surface.height, copy.surface.alpha) = (surface.width, surface.height, surface.alpha);
        }
        let width = surface.width as usize;
        let reads = reads.intersect_rect(&surface.bounds());
        for rect in &reads.rects {
            let (left, right) = (rect.left as usize, rect.right as usize);
            for y in rect.top as usize..rect.bottom as usize {
                copy.surface.pixels[y * width + left..y * width + right].copy_from_slice(&surface.pixels[y * width + left..y * width + right]);
            }
        }
        (copy.drawn, copy.at_us, copy.valid) = (drawn, now_us, reads);
        self.copied += 1;
        true
    }

    /// The copy of program `program`'s window `hwnd`.
    pub fn get(&self, program: u64, hwnd: u32) -> Option<&Surface> {
        self.copies.get(&(program, hwnd)).map(|copy| &copy.surface)
    }

    /// Keep every copy of program `program`'s windows through the next
    /// sweep, as they are: its lock was busy, and the desktop draws it as
    /// it last took it (#563).
    pub fn keep(&mut self, program: u64) {
        for ((of, _), copy) in self.copies.iter_mut() {
            if *of == program {
                copy.seen = true;
            }
        }
    }

    /// Forget the copies not updated since the last sweep (windows gone
    /// or hidden, programs ended).
    pub fn sweep(&mut self) {
        self.copies.retain(|_, copy| core::mem::take(&mut copy.seen));
    }

    /// How many surfaces were copied, and how many copies kept, since the
    /// last call.
    pub fn take_counts(&mut self) -> (u64, u64) {
        (core::mem::take(&mut self.copied), core::mem::take(&mut self.kept))
    }
}

/// Whether top-level window `top` shows what is behind it (#288): the
/// desktop then has what is behind it in the frame before
/// [`compose_window`] blends it over.
pub fn see_through(shared: &SharedState, top: u32) -> bool {
    shared.gui.window(top).is_some_and(|window| crate::win32::see_through::look(window).shows_behind())
}

/// What a desktop that draws windows back to front, and leaves for the
/// end the GL layers (`layers`: each a shot, its window's place, and how
/// many of `drawn` were drawn when it was) and the background where no
/// window is (`covered`: what windows drew so far), must put into `frame`
/// before it composes a see-through window at `place` (screen
/// rectangles) over it (#288): the layers so far, each under the windows
/// drawn after it, and `background` under `place` where nothing is yet.
pub fn put_behind(frame: &mut Surface, background: &Surface, place: &[Rect], covered: &[Rect], drawn: &[Rect], layers: &mut Vec<(LayerShot, i32, i32, usize)>) {
    for (layer, x, y, after) in layers.drain(..) {
        layer.draw_on(frame, x, y, &Region { rects: drawn[after.min(drawn.len())..].to_vec() });
    }
    let behind = Region { rects: place.to_vec() }.subtract(&Region { rects: covered.to_vec() });
    let screen = frame.bounds().intersect(&background.bounds());
    for rect in behind.rects {
        let rect = rect.intersect(&screen);
        if rect.is_empty() {
            continue;
        }
        for y in rect.top..rect.bottom {
            let (row, from) = ((y * frame.width) as usize, (y * background.width) as usize);
            frame.pixels[row + rect.left as usize..row + rect.right as usize]
                .copy_from_slice(&background.pixels[from + rect.left as usize..from + rect.right as usize]);
        }
    }
}

/// Copy `region` (in its coordinates) of `surface` to `(x, y)` of `frame`.
fn blit_surface(frame: &mut Surface, surface: &Surface, x: i32, y: i32, region: &Region) {
    let screen = frame.bounds();
    for rect in &region.rects {
        let to = rect.offset(x, y).intersect(&screen);
        if to.is_empty() {
            continue;
        }
        let n = (to.right - to.left) as usize;
        for dy in to.top..to.bottom {
            let source = ((dy - y) * surface.width + (to.left - x)) as usize;
            let target = (dy * frame.width + to.left) as usize;
            let (to, from) = (&mut frame.pixels[target..target + n], &surface.pixels[source..source + n]);
            if surface.alpha {
                // (A surface with an alpha byte shown opaque.)
                for (d, s) in to.iter_mut().zip(from) {
                    *d = s & 0xFF_FFFF;
                }
            } else {
                to.copy_from_slice(from);
            }
        }
    }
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
            (10, GdiObject::Font(LogFont::named(b"Terminal", 12, 400))),
            (11, GdiObject::Font(LogFont::named(b"Courier", 13, 400))),
            (
                12,
                GdiObject::Font(LogFont::named(b"MS Sans Serif", 13, 400)),
            ),
            (13, GdiObject::Font(LogFont::named(b"System", 16, 700))),
            (14, GdiObject::Font(LogFont::named(b"System", 16, 700))),
            (15, GdiObject::Palette(default_palette())),
            (16, GdiObject::Font(LogFont::named(b"Fixedsys", 15, 400))),
            // DEFAULT_GUI_FONT: "MS Shell Dlg" 8, as on Windows XP and
            // later (FontSubstitutes makes it Microsoft Sans Serif; GDI here
            // draws it with OTW's bitmap face, `ttfont::RASTER_NAMES`).
            (
                17,
                GdiObject::Font(LogFont::named(b"MS Shell Dlg", -11, 400)),
            ),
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
            screen: Surface::new(1, 1, 24),
            ink: screen::ScreenInk::default(),
            shown: None,
            layers: HashMap::new(),
            emf: HashMap::new(),
            emf_play: HashMap::new(),
            printers: HashMap::new(),
            wmf: HashMap::new(),
        }
    }
}

impl GdiState {
    fn alloc(&mut self) -> u32 {
        self.next = self.next.wrapping_add(4);
        if self.next < DYNAMIC_BASE {
            self.next = DYNAMIC_BASE;
        }
        self.next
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
            },
        );
        handle
    }

    pub fn is_stock(handle: u32) -> bool {
        (STOCK_BASE..DYNAMIC_BASE).contains(&handle)
    }

    pub fn font(&self, handle: u32) -> LogFont {
        match self.objects.get(&handle) {
            Some(GdiObject::Font(font)) => font.clone(),
            _ => LogFont::named(b"MS Sans Serif", -11, 400),
        }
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
        let width = if cosmetic_ext || pen.width <= 0 { 1 } else { dc.pen_size(pen.width).0 };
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
            origin: (dc.brush_org.0 + origin.0, dc.brush_org.1 + origin.1),
            mono: self.mono_colors(dc),
            miter: dc.miter_limit,
            nib: if cosmetic_ext(&pen) || pen.width <= 0 { (1, 1) } else { dc.pen_size(pen.width) },
            radius: if cosmetic_ext(&pen) || pen.width <= 0 { (8, 8) } else { dc.pen_radius(pen.width) },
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
    pub face: &'static FontFace,
    pub font: LogFont,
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
    /// 11 is 11.48, 11.5 in sixteenths, so 12; #1036).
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

/// Draw a finished picture (`width` x `height`, 0x00RRGGBB, top row first)
/// at the DC's origin, as SetDIBitsToDevice would: how OpenGL's
/// SwapBuffers and DXGI's Present show a frame.
pub fn draw_frame(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, width: i32, height: i32, pixels: &[u32]) -> bool {
    draw_frame_alpha(ctx, memory, hdc, width, height, pixels, false)
}

/// [`draw_frame`] of a picture whose top byte is its alpha when `alpha`
/// (premultiplied: a DirectComposition target's): kept in a window
/// surface that keeps alpha (a glass window's, #288).
pub fn draw_frame_alpha(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, width: i32, height: i32, pixels: &[u32], alpha: bool) -> bool {
    if pixels.len() < (width.max(0) as usize) * (height.max(0) as usize) {
        return false;
    }
    // A colour surface: the frame's rows straight into it (a 1080p
    // video's frame, every 33 ms: #164), not pixel by pixel through
    // the raster operations.
    let copied = with_dc(ctx, memory, hdc, |target, dctx| {
        if target.surface.is_mono() {
            return false;
        }
        let (dx, dy) = dctx.pt(0, 0);
        copy_frame(target.surface, target.clip, dx, dy, width, height, pixels, alpha);
        true
    });
    match copied {
        Some(true) => return true,
        None => return false,
        Some(false) => {}
    }
    let mut source = Surface::new(width, height, 24);
    for (to, from) in source.pixels.iter_mut().zip(pixels) {
        *to = from & 0xFF_FFFF;
    }
    with_dc(ctx, memory, hdc, |target, dctx| {
        let (dx, dy) = dctx.pt(0, 0);
        let fill = dctx.fill.clone();
        let params = BlitParams {
            dest: Rect::new(dx, dy, dx + width, dy + height),
            src_x: 0,
            src_y: 0,
            src_width: width,
            src_height: height,
            rop: 0xCC,
            fill: &fill,
            origin: dctx.brush_origin(),
            dest_colors: dctx.mono,
            src_background: 0xFFFFFF,
        };
        gfx::blit(target.surface, target.clip, Some(&source), &params);
    })
    .is_some()
}

/// A frame of at least this many pixels is shown as a layer over its
/// window (`present_layer`) rather than copied into the window's surface.
pub const LAYER_PIXELS: usize = 1024 * 768;

/// Show a finished OpenGL picture (as [`draw_frame`]) as its window's
/// layer (`GlLayer`), copied with the process's lock given up (#214).
/// None when it is not one to show so (small, not a window's colour
/// surface): the caller draws it with `draw_frame`.
pub fn present_layer(ctx: &ApiContext, _memory: &mut dyn GuestMemory, hdc: u32, width: i32, height: i32, pixels: &[u32]) -> Option<bool> {
    let count = (width.max(0) as usize) * (height.max(0) as usize);
    if count < LAYER_PIXELS || pixels.len() < count {
        return None;
    }
    let (top, window, x, y, clip, mut back) = {
        let mut shared = ctx.shared.borrow_mut();
        let shared = &mut *shared;
        let window = window_of_dc(shared, hdc)?;
        let resolved = resolve(shared, hdc)?;
        let SurfaceKey::Window(top) = resolved.key else { return None };
        if shared.gdi.surfaces.get(&top).is_none_or(Surface::is_mono) {
            return None;
        }
        let (x, y) = resolved.ctx.pt(0, 0);
        // The buffer the frame before last was in (taken out: another
        // thread presenting meanwhile makes one of its own).
        let back = shared.gdi.layers.get_mut(&top).and_then(|layer| layer.back.take()).unwrap_or_default();
        (top, window, x, y, resolved.clip, back)
    };
    crate::win32::slow::rendering(ctx, || {
        back.resize(count, 0);
        copy_pixels(&mut back, &pixels[..count], 0xFF_FFFF);
    });
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    // (The window may have gone meanwhile.)
    if !shared.gdi.surfaces.contains_key(&top) || shared.gui.window(window).is_none() {
        return Some(false);
    }
    let layer = shared.gdi.layers.entry(top).or_default();
    let shown = core::mem::replace(&mut layer.front, std::sync::Arc::new(back));
    // (Unless the desktop is drawing it just now: the next frame then
    // makes a buffer of its own.)
    layer.back = std::sync::Arc::try_unwrap(shown).ok();
    (layer.window, layer.hosted, layer.x, layer.y, layer.width, layer.height, layer.clip) = (window, 0, x, y, width, height, clip);
    layer.alpha = false;
    layer.translucent = false;
    // (Only the layer: the desktop's copy of the window's surface stays
    // good, #277.)
    shared.gui.mark_layer_dirty();
    Some(true)
}

/// Top-level window `top`'s OpenGL layer, if it has one to show (its GL
/// window still there and visible).
pub fn shown_layer(shared: &SharedState, top: u32) -> Option<&GlLayer> {
    let layer = shared.gdi.layers.get(&top)?;
    shared.gui.window(layer.window).is_some_and(|w| w.visible).then_some(layer)
}

/// Copy pixels, only the bits `keep` (0xFF_FFFF: 0RGB, the top byte
/// cleared), in bands on the processors for a big frame.
///
/// Returns whether every pixel copied has a top byte of 0xFF (opaque, for
/// a frame with alpha).
fn copy_pixels(to: &mut [u32], from: &[u32], keep: u32) -> bool {
    let threads = crate::platform::parallel::threads();
    if threads <= 1 || to.len() < FRAME_PARALLEL_PIXELS {
        let mut all = 0xFF;
        for (d, s) in to.iter_mut().zip(from) {
            *d = s & keep;
            all &= s >> 24;
        }
        return all == 0xFF;
    }
    let opaque = std::sync::atomic::AtomicBool::new(true);
    let per = to.len().div_ceil(threads * 2);
    let parts: Vec<std::sync::Mutex<Option<&mut [u32]>>> = to.chunks_mut(per).map(|c| std::sync::Mutex::new(Some(c))).collect();
    crate::platform::parallel::run(parts.len(), &|i| {
        let Some(part) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
        let _doing = std::doing("gdi frame copy");
        let mut all = 0xFF;
        for (d, s) in part.iter_mut().zip(&from[i * per..]) {
            *d = s & keep;
            all &= s >> 24;
        }
        if all != 0xFF {
            opaque.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    });
    opaque.into_inner()
}

/// Put top-level window `top`'s OpenGL layer into its surface and drop
/// it: for a call that reads the window's pixels, or draws on the GL
/// window itself (what it draws must show above the frame, as on
/// Windows).
pub fn flatten_layer(shared: &mut SharedState, top: u32) {
    let Some(layer) = shared.gdi.layers.remove(&top) else { return };
    if let Some(surface) = shared.gdi.surfaces.get_mut(&top) {
        let bounds = surface.bounds();
        layer.draw_on(surface, 0, 0, bounds);
        // (Its pixels are the surface's now, #277.)
        shared.gui.mark_dirty();
    }
}

/// [`flatten_layer`] for a DC's drawing: when the DC is the layer's own
/// window's, or reads (`reads`) its top-level window's surface.
fn flatten_for_dc(shared: &mut SharedState, hdc: u32, reads: bool) {
    if shared.gdi.layers.is_empty() {
        return;
    }
    let Some(window) = window_of_dc(shared, hdc) else { return };
    let Some((top, _, _)) = crate::win32::user::origin_in_top(&shared.gui, window) else { return };
    // A hosted frame's window is another process's, above the one the DC
    // draws on: only reading the pixels puts it into the surface.
    if shared.gdi.layers.get(&top).is_some_and(|layer| reads || (layer.window == window && layer.hosted == 0)) {
        flatten_layer(shared, top);
    }
}

fn is_screen_dc(shared: &SharedState, hdc: u32) -> bool {
    matches!(shared.gdi.dcs.get(&hdc), Some(Dc { target: DcTarget::Screen, .. }))
}

/// A call is about to read from DC `hdc`: when it is the screen's, its
/// surface becomes the screen as shown now (#919), where it reads (#956).
/// A program that takes a screenshot with `BitBlt(memory DC, ...,
/// GetDC(0), ...)`, a magnifier or a colour picker with GetPixel read the
/// windows, not a surface nothing was drawn on. `area`: the logical
/// rectangle read, (x, y, width, height), its extents negative for a
/// StretchBlt's mirrored source; `pad`: the pixels more each side read
/// (a stretch's rounding, a negative extent's first pixel).
fn read_screen(shared: &mut SharedState, hdc: u32, (x, y, w, h): (i32, i32, i32, i32), pad: i32) {
    if !is_screen_dc(shared, hdc) {
        return;
    }
    let Some(resolved) = resolve(shared, hdc) else { return };
    let (x0, y0) = resolved.ctx.pt(x, y);
    let (x1, y1) = resolved.ctx.pt(x.saturating_add(w), y.saturating_add(h));
    // (A mirrored DC's point is the pixel left of its mirror image's.)
    let (x0, x1) = if resolved.ctx.attrs.mirrored() { (x0.saturating_add(1), x1.saturating_add(1)) } else { (x0, x1) };
    let area = Rect::new(x0.min(x1).saturating_sub(pad), y0.min(y1).saturating_sub(pad), x0.max(x1).saturating_add(pad), y0.max(y1).saturating_add(pad));
    refresh_screen(shared, area);
}

/// The screen DC's surface becomes the screen as shown inside `area` (in
/// the screen's pixels), what the program drew on it over it: from the
/// host (whole rows) or, in the headless runner, composed (#956).
fn refresh_screen(shared: &mut SharedState, area: Rect) {
    let mut surface = std::mem::replace(&mut shared.gdi.screen, Surface::new(0, 0, 24));
    match shared.gdi.shown {
        Some(read) => {
            read(&mut surface, area.top..area.bottom);
            let rows = Rect::new(0, area.top, surface.width, area.bottom);
            shared.gdi.ink.show(&mut surface, rows);
        }
        None => {
            let (w, h) = shared.gui.screen;
            if (surface.width, surface.height, surface.bits_per_pixel) != (w, h, 24) {
                surface = Surface::new(w, h, 24);
            }
            screen::compose_area(shared, area, &mut surface);
        }
    }
    shared.gdi.screen = surface;
}

/// A call is about to draw on DC `hdc`: when it is the screen's, its
/// surface becomes the whole screen as shown (what it draws may read it:
/// R2_XORPEN, PATINVERT), and the copy returned is what [`drawn_on_screen`]
/// tells the drawing by (#955).
fn draw_on_screen(shared: &mut SharedState, hdc: u32) -> Option<Surface> {
    if !is_screen_dc(shared, hdc) {
        return None;
    }
    refresh_screen(shared, Rect::new(0, 0, i32::MAX, i32::MAX));
    Some(shared.gdi.screen.clone())
}

/// A call drew on the screen DC, which was `before`: what it changed
/// shows over the screen (#955).
fn drawn_on_screen(shared: &mut SharedState, before: Option<Surface>) {
    let Some(before) = before else { return };
    let serial = shared.gdi.ink.serial();
    shared.gdi.ink.record(&before, &shared.gdi.screen);
    if shared.gdi.ink.serial() != serial {
        shared.gui.mark_layer_dirty();
    }
}

/// Invert (XOR with white) the pixels of `rects` of the screen (screen
/// pixels, none twice), as PatBlt(DSTINVERT) on the screen DC does: they
/// show over the windows until what is under them changes, and the same
/// call again takes them off. The move/size loop's outline (#1011).
pub(crate) fn invert_on_screen(shared: &mut SharedState, rects: &[Rect]) {
    let (w, h) = shared.gui.screen;
    if rects.iter().all(|rect| rect.intersect(&Rect::new(0, 0, w, h)).is_empty()) {
        return;
    }
    refresh_screen(shared, Rect::new(0, 0, i32::MAX, i32::MAX));
    let before = shared.gdi.screen.clone();
    let surface = &mut shared.gdi.screen;
    let bounds = surface.bounds();
    let stride = surface.width.max(0) as usize;
    for rect in rects {
        let rect = rect.intersect(&bounds);
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                if let Some(pixel) = surface.pixels.get_mut(y as usize * stride + x as usize) {
                    *pixel ^= 0xFF_FFFF;
                }
            }
        }
    }
    drawn_on_screen(shared, Some(before));
}

/// Show a frame another process drew for its window `hosted`, a child of
/// our window `window` (top-level `top`), as `top`'s layer: at (`x`,
/// `y`) of `top`'s surface, inside `clip`. It stays above what this
/// process draws on `window` until the next frame (#266).
#[allow(clippy::too_many_arguments)]
///
/// With `alpha` the frame's top byte is its alpha (premultiplied): a
/// see-through window is composed with it (#288).
pub fn show_hosted(shared: &mut SharedState, top: u32, window: u32, hosted: u32, x: i32, y: i32, clip: Region, width: i32, height: i32, pixels: &[u32], alpha: bool) {
    let count = (width.max(0) as usize) * (height.max(0) as usize);
    if pixels.len() < count {
        return;
    }
    let layer = shared.gdi.layers.entry(top).or_default();
    let mut back = layer.back.take().unwrap_or_default();
    back.resize(count, 0);
    let opaque = copy_pixels(&mut back, &pixels[..count], if alpha { u32::MAX } else { 0xFF_FFFF });
    let shown = core::mem::replace(&mut layer.front, std::sync::Arc::new(back));
    layer.back = std::sync::Arc::try_unwrap(shown).ok();
    (layer.window, layer.hosted, layer.x, layer.y, layer.width, layer.height, layer.clip) = (window, hosted, x, y, width, height, clip);
    layer.alpha = alpha;
    // (Opaque throughout: copied over the window as before, #338.)
    layer.translucent = alpha && !opaque;
    shared.gui.mark_layer_dirty();
}

/// Copy a `width` x `height` frame of 0RGB pixels (the top byte is
/// ignored) to (`dx`, `dy`) of a colour `surface`, inside `clip`. With
/// `alpha` the top byte is the frame's alpha (premultiplied, a
/// DirectComposition picture's): kept by a surface with an alpha byte (a
/// glass window's, #288), dropped by others.
#[allow(clippy::too_many_arguments)]
pub(crate) fn copy_frame(surface: &mut Surface, clip: &Region, dx: i32, dy: i32, width: i32, height: i32, pixels: &[u32], alpha: bool) {
    let keep = if alpha { surface.keep() } else { 0xFF_FFFF };
    let dest = Rect::new(dx, dy, dx + width, dy + height);
    let region = clip.intersect_rect(&dest.intersect(&surface.bounds()));
    let stride = surface.width as usize;
    for band in &region.rects {
        let n = (band.right - band.left) as usize;
        for y in band.top..band.bottom {
            let at = y as usize * stride + band.left as usize;
            surface.mark_drawn(at..at + n);
        }
        let copy_row = |y: i32, row: &mut [u32]| {
            let from = ((y - dy) * width + (band.left - dx)) as usize;
            let to = band.left as usize;
            for (d, s) in row[to..to + n].iter_mut().zip(&pixels[from..from + n]) {
                *d = s & keep;
            }
        };
        let rows = (band.bottom - band.top).max(0) as usize;
        let area = &mut surface.pixels[band.top as usize * stride..band.bottom as usize * stride];
        // A video's frame (8 MB at 1080p, each SwapBuffers, with the
        // process's lock held): bands of rows on the processors (#202).
        let threads = crate::platform::parallel::threads();
        if threads <= 1 || n * rows < FRAME_PARALLEL_PIXELS {
            for (k, row) in area.chunks_mut(stride).enumerate() {
                copy_row(band.top + k as i32, row);
            }
            continue;
        }
        let per = rows.div_ceil(threads * 2).max(8);
        let parts: Vec<std::sync::Mutex<Option<&mut [u32]>>> = area.chunks_mut(per * stride).map(|c| std::sync::Mutex::new(Some(c))).collect();
        crate::platform::parallel::run(parts.len(), &|i| {
            let Some(part) = parts[i].lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
            let _doing = std::doing("gdi frame copy");
            for (k, row) in part.chunks_mut(stride).enumerate() {
                copy_row(band.top + (i * per + k) as i32, row);
            }
        });
    }
}

/// A frame of at least this many pixels is copied on several processors
/// (`copy_frame`).
const FRAME_PARALLEL_PIXELS: usize = 256 * 1024;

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
    let font = gdi.font(dc.attrs.font);
    let mut attrs = dc.attrs.clone();
    if attrs.mirrored() {
        attrs.layout_width = mirror::width(shared, dc);
    }
    let ctx = DrawCtx {
        stroke: gdi.stroke(&dc.attrs),
        pen: gdi.pen_draw(&dc.attrs, origin),
        fill: gdi.fill_of(&dc.attrs, dc.attrs.brush),
        mono: gdi.mono_colors(&dc.attrs),
        face: font.face(),
        font,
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
        key => put_surface(shared, key, surface),
    }
}

fn put_surface(shared: &mut SharedState, key: SurfaceKey, surface: Surface) {
    match key {
        SurfaceKey::Window(hwnd) => {
            shared.gdi.surfaces.insert(hwnd, surface);
            shared.gui.mark_dirty();
        }
        SurfaceKey::Bitmap(handle) => {
            if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
                bitmap.surface = surface;
            }
        }
        SurfaceKey::Screen => shared.gdi.screen = surface,
    }
}

// ── DIB encoding ───────────────────────────────────────────────────────────

/// A parsed BITMAPINFO.
#[derive(Clone, Debug)]
pub struct DibInfo {
    pub width: i32,
    pub height: i32,
    pub bpp: u16,
    pub compression: u32,
    pub size_image: u32,
    pub header_size: u32,
    pub colors: Vec<Rgb>,
    pub color_count: usize,
    pub masks: Option<(u32, u32, u32)>,
    /// Address of the colour table in guest memory.
    pub table_va: u32,
}

impl DibInfo {
    pub fn stride(&self) -> usize {
        ((self.width.unsigned_abs() as usize)
            .saturating_mul(self.bpp as usize)
            .saturating_add(31)
            / 32)
            .saturating_mul(4)
    }

    /// The size of the bits: run-length encoded bitmaps give theirs in the
    /// header (and may be larger than the decoded rows).
    pub fn image_size(&self) -> usize {
        if (self.compression == 1 || self.compression == 2) && self.size_image != 0 {
            return self.size_image as usize;
        }
        self.stride()
            .saturating_mul(self.height.unsigned_abs() as usize)
    }
}

fn read_u16(memory: &mut dyn GuestMemory, va: u32) -> u16 {
    memory
        .read_bytes(va, 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .unwrap_or(0)
}

fn read_i32(memory: &mut dyn GuestMemory, va: u32) -> i32 {
    memory.read_u32(va).unwrap_or(0) as i32
}

/// Read a BITMAPINFO (or BITMAPCOREINFO) and its colour table. `usage` 1
/// (`DIB_PAL_COLORS`) maps 16-bit palette indexes through `palette`.
pub fn read_dib_info(
    memory: &mut dyn GuestMemory,
    va: u32,
    usage: u32,
    palette: &[Rgb],
) -> Option<DibInfo> {
    if va == 0 {
        return None;
    }
    let header_size = memory.read_u32(va)?;
    let (width, height, bpp, compression, size_image, clr_used, table_va, quad) =
        if header_size == 12 {
            (
                read_u16(memory, va + 4) as i16 as i32,
                read_u16(memory, va + 6) as i16 as i32,
                read_u16(memory, va + 10),
                0,
                0,
                0,
                va + 12,
                false,
            )
        } else {
            (
                read_i32(memory, va + 4),
                read_i32(memory, va + 8),
                read_u16(memory, va + 14),
                memory.read_u32(va + 16)?,
                memory.read_u32(va + 20)?,
                memory.read_u32(va + 32)?,
                va + header_size,
                true,
            )
        };
    // GDI rejects headers with impossible dimensions or depths.
    if width <= 0
        || width > 32768
        || height == 0
        || height.unsigned_abs() > 32768
        || !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32)
        // (A picture larger than a surface may be is not made either: up
        // to 4 GiB of pixels from a header's numbers, #348.)
        || !crate::win32::gfx::surface_fits(width, height.saturating_abs())
    {
        return None;
    }
    let mut masks = None;
    let mut table_va = table_va;
    if compression == 3 {
        // BI_BITFIELDS is for 16 and 32 bits a pixel only (Wine's tests
        // of every depth and compression: Windows fails the others).
        if bpp != 16 && bpp != 32 {
            return None;
        }
        // The masks are where a BITMAPINFO's colours start, even in a
        // BITMAPV4/V5 header (its bV4RedMask..bV4BlueMask are there);
        // what follows them starts after the larger of the two (#269).
        let r = memory.read_u32(va + 40)?;
        let g = memory.read_u32(va + 44)?;
        let b = memory.read_u32(va + 48)?;
        masks = Some((r, g, b));
        table_va = va + header_size.max(52);
    }
    let color_count = if bpp <= 8 {
        if clr_used == 0 || clr_used > (1 << bpp) {
            1usize << bpp
        } else {
            clr_used as usize
        }
    } else {
        clr_used as usize
    };
    // Only a table of 2, 16 or 256 colours is read. Above 8 bits a pixel
    // biClrUsed counts an optional table GDI does not use, and programs
    // leave it as it was: Windows 95 Paint's 24-bit section came with
    // 0x7FB77A72, and room for that many colours, 8 GiB asked of the
    // bare-metal kernel's heap, stopped OTW (#336).
    let mut colors = Vec::with_capacity(if bpp <= 8 { color_count } else { 0 });
    if bpp <= 8 {
        if usage == 1 {
            for index in 0..color_count {
                let entry = read_u16(memory, table_va + index as u32 * 2) as usize;
                colors.push(palette.get(entry).copied().unwrap_or(0));
            }
        } else {
            let entry_size = if quad { 4 } else { 3 };
            let bytes = memory.read_bytes(table_va, color_count * entry_size)?;
            for chunk in bytes.chunks(entry_size) {
                colors.push((chunk[2] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[0] as u32);
            }
        }
    }
    Some(DibInfo {
        width,
        height,
        bpp,
        compression,
        size_image,
        header_size,
        colors,
        color_count,
        masks,
        table_va,
    })
}

/// A packed DIB (a BITMAPINFO followed by its pixels) at `va`, decoded
/// into a bitmap surface: 1 bit per pixel when it is plain black and white,
/// as Windows keeps such bitmaps monochrome. `bits_va` says where the
/// pixels start when they do not follow the colour table (bitmap files).
pub fn surface_from_dib(
    memory: &mut dyn GuestMemory,
    va: u32,
    bits_va: Option<u32>,
) -> Option<Surface> {
    let info = read_dib_info(memory, va, 0, &default_palette())?;
    let table = if info.bpp <= 8 {
        info.color_count as u32 * if info.header_size == 12 { 3 } else { 4 }
    } else {
        0
    };
    let bits_va = bits_va.unwrap_or(info.table_va + table);
    let size = if info.compression == 1 || info.compression == 2 {
        info.size_image as usize
    } else {
        info.image_size()
    };
    let bits = memory.read_bytes(bits_va, size).unwrap_or_default();
    let mono =
        info.bpp == 1 && info.colors.first() == Some(&0) && info.colors.get(1) == Some(&0xFFFFFF);
    let mut surface = Surface::new(info.width.abs(), info.height.abs(), if mono { 1 } else { 24 });
    decode_dib(&info, &bits, &mut surface, 0, info.height.unsigned_abs() as usize);
    Some(surface)
}

/// The picture in a `.bmp` file (`LoadImage` with `LR_LOADFROMFILE`).
pub fn surface_from_bmp_file(bytes: &[u8]) -> Option<Surface> {
    /// A file's bytes seen as guest memory, from address 0x1000 on.
    struct FileBytes<'a>(&'a [u8]);
    impl GuestMemory for FileBytes<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            let start = va.checked_sub(0x1000)? as usize;
            let end = start.checked_add(len)?.min(self.0.len());
            // Short pixel data reads what there is; the rest stays black,
            // as far as a surface's pixels go (an RLE bitmap's
            // biSizeImage, up to 4 GiB, was padded whatever the file,
            // #350; its decoder stops where the data does).
            let mut out = self.0.get(start..end)?.to_vec();
            out.resize(len.min(4 * crate::win32::gfx::SURFACE_LARGEST).max(out.len()), 0);
            Some(out)
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
    }
    if bytes.len() < 14 + 12 || &bytes[..2] != b"BM" {
        return None;
    }
    let offset = u32::from_le_bytes([bytes[10], bytes[11], bytes[12], bytes[13]]);
    let mut memory = FileBytes(bytes);
    surface_from_dib(&mut memory, 0x1000 + 14, (offset != 0).then(|| 0x1000 + offset))
}

/// `surface` scaled to `width` x `height` (nearest pixel).
/// (Not past a surface's budget: the caller checks `surface_fits` first.)
pub fn scaled_surface(surface: &Surface, width: i32, height: i32) -> Surface {
    if (width, height) == (surface.width, surface.height) || width <= 0 || height <= 0 || !crate::win32::gfx::surface_fits(width, height) {
        return surface.clone();
    }
    let mut out = Surface::new(width, height, surface.bits_per_pixel);
    for y in 0..height {
        let sy = (y as i64 * surface.height as i64 / height as i64) as i32;
        for x in 0..width {
            let sx = (x as i64 * surface.width as i64 / width as i64) as i32;
            if let Some(color) = surface.get(sx, sy) {
                out.put(x, y, color);
            }
        }
    }
    out
}

/// A BI_BITFIELDS colour mask as GDI reads it: where its lowest run of
/// set bits starts and how long the run is (a mask of 0: an empty field).
/// GDI takes any mask (#269): 565, 555, 888, 10-10-10, or bits that do
/// not even look like a colour; only CreateDIBSection and SetDIBits
/// refuse a mask of 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    shift: u32,
    len: u32,
}

impl Field {
    pub fn of(mask: u32) -> Field {
        if mask == 0 {
            return Field { shift: 0, len: 0 };
        }
        let shift = mask.trailing_zeros();
        Field { shift, len: (mask >> shift).trailing_ones() }
    }

    /// The top bits of an 8-bit channel the field keeps (all 8 when it
    /// is longer, the rest of it 0).
    fn top(self) -> u32 {
        match self.len {
            0 => 0,
            1..=7 => (0xFF00 >> self.len) & 0xFF,
            _ => 0xFF,
        }
    }

    /// The 8-bit channel in `pixel`: the field's top 8 bits, a shorter
    /// field's bits repeated into the low ones (Wine's dibdrv get_field,
    /// what Windows' tests of it pin down).
    pub fn get(self, pixel: u32) -> u32 {
        if self.len == 0 {
            return 0;
        }
        let shift = self.shift as i32 + self.len as i32 - 8;
        let value = (if shift < 0 { pixel << -shift } else { pixel >> shift }) & self.top();
        if self.len < 8 { value | value >> self.len } else { value }
    }

    /// An 8-bit channel put into the field: its top bits, a longer
    /// field's low bits 0 (Wine's put_field).
    pub fn put(self, channel: u32) -> u32 {
        if self.len == 0 {
            return 0;
        }
        let shift = self.shift as i32 + self.len as i32 - 8;
        let value = channel & self.top();
        if shift < 0 { value >> -shift } else { value << shift }
    }
}

/// The three fields of a 16- or 32-bit pixel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fields([Field; 3]);

impl Fields {
    pub fn of((red, green, blue): (u32, u32, u32)) -> Fields {
        Fields([Field::of(red), Field::of(green), Field::of(blue)])
    }

    /// A pixel as 0x00RRGGBB.
    pub fn rgb(self, pixel: u32) -> u32 {
        let [r, g, b] = self.0;
        r.get(pixel) << 16 | g.get(pixel) << 8 | b.get(pixel)
    }

    /// 0x00RRGGBB as a pixel.
    pub fn pixel(self, rgb: u32) -> u32 {
        let [r, g, b] = self.0;
        r.put((rgb >> 16) & 0xFF) | g.put((rgb >> 8) & 0xFF) | b.put(rgb & 0xFF)
    }
}

/// The masks of a 16-bit BI_RGB pixel (5-5-5).
pub const MASKS_555: (u32, u32, u32) = (0x7C00, 0x03E0, 0x001F);

/// The masks a DIB of `bpp` bits with `masks` lays its pixels out by:
/// its own for BI_BITFIELDS, BI_RGB's (555, 888) otherwise.
fn masks_of(bpp: u16, masks: Option<(u32, u32, u32)>) -> (u32, u32, u32) {
    masks.unwrap_or(if bpp == 16 { MASKS_555 } else { STANDARD_MASKS })
}

fn expand(value: u32, mask: u32) -> u32 {
    Field::of(mask).get(value)
}

/// Decode DIB rows `start..start+lines` (bottom-up numbering for positive
/// heights) into `surface`.
pub fn decode_dib(info: &DibInfo, bits: &[u8], surface: &mut Surface, start: usize, lines: usize) {
    let width = info.width.unsigned_abs() as usize;
    let height = info.height.unsigned_abs() as usize;
    let bottom_up = info.height > 0;
    if info.compression == 1 || info.compression == 2 {
        decode_rle(info, bits, surface);
        return;
    }
    let stride = info.stride();
    let plain_rows = !surface.is_mono() && (info.bpp == 24 || (info.bpp == 32 && info.masks.is_none_or(|masks| masks == STANDARD_MASKS)));
    // A 32-bit pixel's alpha byte, into a surface that keeps it (#264).
    let keep = surface.keep();
    // Where a 16- or 32-bit pixel's colours are (#269).
    let fields = Fields::of(masks_of(info.bpp, info.masks));
    for line in start..(start + lines).min(height) {
        let row_offset = (line - start) * stride;
        let y = if bottom_up { height - 1 - line } else { line };
        if row_offset + stride > bits.len() {
            break;
        }
        let row = &bits[row_offset..row_offset + stride];
        // 24- and 32-bit rows (a window's backing store) straight into the
        // surface's row: a 1080p BitBlt decodes two million pixels (#212).
        if plain_rows {
            let surface_width = surface.width.max(0) as usize;
            if y >= surface.height.max(0) as usize {
                continue;
            }
            let out = &mut surface.pixels[y * surface_width..y * surface_width + width.min(surface_width)];
            if info.bpp == 32 {
                for (to, from) in out.iter_mut().zip(row.chunks_exact(4)) {
                    *to = u32::from_le_bytes([from[0], from[1], from[2], from[3]]) & keep;
                }
            } else {
                for (to, from) in out.iter_mut().zip(row.chunks_exact(3)) {
                    *to = u32::from_le_bytes([from[0], from[1], from[2], 0]);
                }
            }
            continue;
        }
        for x in 0..width {
            let color = match info.bpp {
                1 => {
                    let index = (row[x / 8] >> (7 - x % 8)) & 1;
                    info.colors
                        .get(index as usize)
                        .copied()
                        .unwrap_or(if index == 0 { 0 } else { 0xFFFFFF })
                }
                4 => {
                    let byte = row[x / 2];
                    let index = if x % 2 == 0 { byte >> 4 } else { byte & 0xF };
                    info.colors.get(index as usize).copied().unwrap_or(0)
                }
                8 => info.colors.get(row[x] as usize).copied().unwrap_or(0),
                16 => fields.rgb(u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) as u32),
                24 => {
                    (row[x * 3 + 2] as u32) << 16 | (row[x * 3 + 1] as u32) << 8 | row[x * 3] as u32
                }
                32 => {
                    let value = u32::from_le_bytes([
                        row[x * 4],
                        row[x * 4 + 1],
                        row[x * 4 + 2],
                        row[x * 4 + 3],
                    ]);
                    fields.rgb(value)
                }
                _ => 0,
            };
            surface.put(x as i32, y as i32, color);
        }
    }
}

fn decode_rle(info: &DibInfo, bits: &[u8], surface: &mut Surface) {
    let height = info.height.unsigned_abs() as i32;
    let four = info.compression == 2;
    let (mut x, mut line) = (0i32, 0i32);
    let mut index = 0usize;
    let put = |x: i32, line: i32, value: u8, surface: &mut Surface| {
        let y = height - 1 - line;
        let color = info.colors.get(value as usize).copied().unwrap_or(0);
        surface.put(x, y, color);
    };
    while index + 1 < bits.len() {
        let count = bits[index];
        let value = bits[index + 1];
        index += 2;
        if count > 0 {
            for n in 0..count {
                let v = if four {
                    if n % 2 == 0 {
                        value >> 4
                    } else {
                        value & 0xF
                    }
                } else {
                    value
                };
                put(x, line, v, surface);
                x += 1;
            }
            continue;
        }
        match value {
            0 => {
                x = 0;
                line += 1;
            }
            1 => break,
            2 => {
                if index + 1 < bits.len() {
                    x += bits[index] as i32;
                    line += bits[index + 1] as i32;
                    index += 2;
                }
            }
            absolute => {
                let n = absolute as usize;
                let bytes = if four { n.div_ceil(2) } else { n };
                for k in 0..n {
                    let v = if four {
                        let byte = *bits.get(index + k / 2).unwrap_or(&0);
                        if k % 2 == 0 {
                            byte >> 4
                        } else {
                            byte & 0xF
                        }
                    } else {
                        *bits.get(index + k).unwrap_or(&0)
                    };
                    put(x, line, v, surface);
                    x += 1;
                }
                index += bytes + (bytes & 1);
            }
        }
    }
}

/// Encode surface rows into DIB bits for `info`'s format.
pub fn encode_dib(info: &DibInfo, surface: &Surface, start: usize, lines: usize) -> Vec<u8> {
    let width = info.width.unsigned_abs() as usize;
    let height = info.height.unsigned_abs() as usize;
    let bottom_up = info.height > 0;
    let stride = info.stride();
    let lines = lines.min(height.saturating_sub(start));
    let mut out = vec![0u8; stride * lines];
    let mut cache: HashMap<Rgb, u8> = HashMap::new();
    // A surface's alpha bytes go into 32-bit pixels that have them
    // (BI_RGB, the standard masks); else they are 0 (#264).
    let standard = info.masks.is_none_or(|masks| masks == STANDARD_MASKS);
    let keep = surface.keep();
    // Where a 16- or 32-bit pixel's colours go (#269).
    let fields = Fields::of(masks_of(info.bpp, info.masks));
    for line in start..start + lines {
        let y = if bottom_up { height - 1 - line } else { line };
        let row = &mut out[(line - start) * stride..(line - start + 1) * stride];
        for x in 0..width {
            let color = surface.get(x as i32, y as i32).unwrap_or(0);
            match info.bpp {
                1 => {
                    let index = if info.colors.len() >= 2 {
                        *cache
                            .entry(color)
                            .or_insert_with(|| nearest_index(&info.colors, color) as u8)
                    } else {
                        u8::from(color == 0xFFFFFF)
                    };
                    if index != 0 {
                        row[x / 8] |= 0x80 >> (x % 8);
                    }
                }
                4 => {
                    let index = *cache
                        .entry(color)
                        .or_insert_with(|| nearest_index(&info.colors, color) as u8);
                    if x % 2 == 0 {
                        row[x / 2] |= index << 4;
                    } else {
                        row[x / 2] |= index & 0xF;
                    }
                }
                8 => {
                    row[x] = *cache
                        .entry(color)
                        .or_insert_with(|| nearest_index(&info.colors, color) as u8);
                }
                16 => {
                    let value = fields.pixel(color) as u16;
                    row[x * 2..x * 2 + 2].copy_from_slice(&value.to_le_bytes());
                }
                24 => {
                    row[x * 3] = color as u8;
                    row[x * 3 + 1] = (color >> 8) as u8;
                    row[x * 3 + 2] = (color >> 16) as u8;
                }
                32 => {
                    // BI_RGB's layout (most 32-bit DIBs, VLC's) as it is;
                    // other masks a field at a time (#269).
                    let value = if standard { color & keep } else { fields.pixel(color) };
                    row[x * 4..x * 4 + 4].copy_from_slice(&value.to_le_bytes());
                }
                _ => {}
            }
        }
    }
    out
}

fn dib_section_info(section: &DibSection) -> DibInfo {
    DibInfo {
        width: section.width,
        height: section.height,
        bpp: section.bpp,
        compression: if section.masks.is_some() { 3 } else { 0 },
        size_image: 0,
        header_size: 40,
        colors: section.colors.clone(),
        color_count: section.colors.len(),
        masks: section.masks,
        table_va: 0,
    }
}

/// Refresh a DIB section's host surface from its guest bits.
fn sync_in(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        if let Some(section) = &bitmap.dib {
            let info = dib_section_info(section);
            if let Some(bits) = memory.read_bytes(section.bits, info.image_size()) {
                let lines = info.height.unsigned_abs() as usize;
                decode_dib(&info, &bits, &mut bitmap.surface, 0, lines);
            }
        }
    }
}

/// Refresh rows `top..bottom` (of the surface, top-down) of a DIB
/// section's host surface from its guest bits: what a blit reads of it.
/// Qt flushes a few rows of its window's backing store (a DIB section as
/// large as the window) at a time; reading and decoding all of it for
/// each flush held VLC's process lock 5 ms a BitBlt (#176).
fn sync_in_rows(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32, top: i32, bottom: i32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        if let Some(section) = &bitmap.dib {
            let info = dib_section_info(section);
            let height = info.height.unsigned_abs() as i32;
            let (top, bottom) = (top.clamp(0, height), bottom.clamp(0, height));
            if top >= bottom {
                return;
            }
            // DIB lines count from the bottom row in a bottom-up section.
            let first = if info.height > 0 { height - bottom } else { top } as usize;
            let lines = (bottom - top) as usize;
            let stride = info.stride();
            if let Some(bits) = memory.read_bytes(section.bits + (first * stride) as u32, lines * stride) {
                decode_dib(&info, &bits, &mut bitmap.surface, first, lines);
            }
        }
    }
}

/// A blit's source rows of at least this many bytes are read and decoded
/// without the process's lock (`sync_in_rows_unlocked`); for less, giving
/// the lock up and taking it back costs more than it saves.
const UNLOCKED_DIB_BYTES: usize = 64 * 1024;

/// What `sync_in_rows_unlocked` decoded: the section, its bits, the rows
/// (of the surface, top-down) and their pixels.
struct DecodedRows {
    handle: u32,
    bits: u32,
    top: i32,
    bottom: i32,
    pixels: Vec<Rgb>,
}

/// [`sync_in_rows`]' reading and decoding, done without the process's lock
/// where the memory can be read so (`GuestMemory::read_bytes_unlocked`):
/// Qt flushes its window's backing store (a DIB section as large as the
/// window) with BitBlt, 260 times in 5 seconds of a 1080p video in VLC,
/// 1.4 ms of vlc.exe's lock each (#212). The rows are put into the
/// section's surface later, with the lock (`put_decoded_rows`). None when
/// they could not be read so (or are too few to be worth it): the caller
/// reads them with the lock. The program's pixels are its own memory:
/// another of its threads changing them meanwhile is a race in the
/// program, as on Windows.
fn sync_in_rows_unlocked(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, top: i32, bottom: i32) -> Option<DecodedRows> {
    let (info, bits, top, bottom, bpp) = {
        let shared = ctx.shared.borrow();
        let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&handle) else { return None };
        let section = bitmap.dib.as_ref()?;
        let info = dib_section_info(section);
        let height = info.height.unsigned_abs() as i32;
        // (Run-length encoded and odd sections: the usual way.)
        if bitmap.surface.width != info.width.abs() || bitmap.surface.height != height || info.compression == 1 || info.compression == 2 {
            return None;
        }
        (info, section.bits, top.clamp(0, height), bottom.clamp(0, height), (bitmap.surface.bits_per_pixel, bitmap.surface.alpha))
    };
    let lines = (bottom - top).max(0) as usize;
    let stride = info.stride();
    if lines * stride < UNLOCKED_DIB_BYTES {
        return None;
    }
    let height = info.height.unsigned_abs() as i32;
    let first = if info.height > 0 { height - bottom } else { top } as usize;
    let pixels = crate::win32::slow::rendering(ctx, || {
        let data = memory.read_bytes_unlocked(bits + (first * stride) as u32, lines * stride)?;
        // The rows as a section of their own, `lines` high: its row 0 is
        // the surface's row `top`, bottom-up or top-down alike.
        let mut part_info = info.clone();
        part_info.height = if info.height > 0 { lines as i32 } else { -(lines as i32) };
        let mut part = Surface::new(info.width.abs(), lines as i32, bpp.0);
        part.alpha = bpp.1;
        decode_dib(&part_info, &data, &mut part, 0, lines);
        Some(part.pixels)
    })?;
    Some(DecodedRows { handle, bits, top, bottom, pixels })
}

/// Put rows `sync_in_rows_unlocked` decoded into their section's surface:
/// false if the section changed meanwhile (gone, other bits, another
/// size), and the caller reads them again with the lock.
fn put_decoded_rows(shared: &mut SharedState, rows: &DecodedRows) -> bool {
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&rows.handle) else { return false };
    let Some(section) = &bitmap.dib else { return false };
    let width = bitmap.surface.width.max(0) as usize;
    let span = rows.top.max(0) as usize * width..rows.bottom.max(0) as usize * width;
    if section.bits != rows.bits || section.width.abs() != bitmap.surface.width || rows.pixels.len() != span.len() || span.end > bitmap.surface.pixels.len() {
        return false;
    }
    bitmap.surface.pixels[span].copy_from_slice(&rows.pixels);
    true
}

/// A copy of a bitmap's pixels (DIB sections read from guest memory),
/// their colour only (0x00RRGGBB).
pub fn bitmap_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Surface> {
    let mut shared = ctx.shared.borrow_mut();
    sync_in(memory, &mut shared, handle);
    let mut surface = shared.gdi.bitmap_surface(handle)?.clone();
    if surface.alpha {
        surface.alpha = false;
        surface.pixels.iter_mut().for_each(|pixel| *pixel &= 0xFF_FFFF);
    }
    Some(surface)
}

/// A copy of a bitmap's pixels with their alpha, when it keeps one
/// (`Surface::alpha`: a 32-bit bitmap's top byte).
pub fn bitmap_argb(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Surface> {
    let mut shared = ctx.shared.borrow_mut();
    sync_in(memory, &mut shared, handle);
    shared.gdi.bitmap_surface(handle).cloned()
}

/// A new device-dependent bitmap object holding `surface`.
pub fn insert_bitmap(ctx: &ApiContext, surface: Surface) -> u32 {
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(Bitmap { surface, dib: None }))
}

/// Write a DIB section's host surface back to its guest bits. A section
/// whose pixels do not all survive a trip through 8 bits a channel keeps
/// the bits of the pixels not drawn ([`keep_undrawn`]).
fn sync_out(memory: &mut dyn GuestMemory, shared: &mut SharedState, handle: u32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        let drawn = bitmap.surface.drawn.take();
        if let Some(section) = &bitmap.dib {
            let drawn = drawn.filter(|_| bitmap.surface.width == section.width.abs() && bitmap.surface.height == section.height.abs());
            let info = dib_section_info(section);
            let lines = info.height.unsigned_abs() as usize;
            let mut bits = encode_dib(&info, &bitmap.surface, 0, lines);
            if let Some(fields) = lossy_fields(section) {
                if let Some(old) = memory.read_bytes(section.bits, bits.len()) {
                    keep_undrawn(fields, (section.bpp, section.width, section.height), drawn.as_deref(), &old, &mut bits);
                }
            }
            let _ = memory.write_bytes(section.bits, &bits);
        }
    }
}

/// Start noting which pixels of a DIB section's surface a drawing call
/// writes, if it is one whose pixels do not all survive a trip through 8
/// bits a channel ([`sync_out`] writes it back by them).
fn track_drawing(shared: &mut SharedState, handle: u32) {
    if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) {
        if bitmap.dib.as_ref().is_some_and(|section| lossy_fields(section).is_some()) {
            bitmap.surface.track_drawing();
        }
    }
}

/// The fields of a section whose pixels do not all survive a trip through
/// 8 bits a channel: 16-bit ones (the bit 555 leaves over) and 32-bit ones
/// with masks other than 888 (fields longer than 8 bits, bits no field
/// has). Not BI_RGB's 32 bits, which go as they are.
fn lossy_fields(section: &DibSection) -> Option<Fields> {
    let standard = section.masks.is_none_or(|masks| masks == STANDARD_MASKS);
    (section.bpp == 16 || (section.bpp == 32 && !standard)).then(|| Fields::of(masks_of(section.bpp, section.masks)))
}

/// Each `bpp`-bit pixel of `new` (a section's bits encoded from its
/// surface) that was not drawn goes back to its `old` pixel: GDI on
/// Windows leaves the pixels it does not draw as they are, the low bits of
/// a 10-bit field and bits outside the masks with them (#269), and writes
/// a drawn one whole, the fields and 0 elsewhere, even in the colour it
/// already had (#321). `drawn` has a bit a pixel, set for the drawn ones;
/// without it (a surface changed in a way not tracked) a pixel whose
/// colour is its old pixel's counts as not drawn.
fn keep_undrawn(fields: Fields, (bpp, width, height): (u16, i32, i32), drawn: Option<&[u64]>, old: &[u8], new: &mut [u8]) {
    let size = bpp as usize / 8;
    let width = width.unsigned_abs() as usize;
    let lines = height.unsigned_abs() as usize;
    let stride = (width * bpp as usize).div_ceil(32) * 4;
    let pixel = |bytes: &[u8]| bytes.iter().rev().fold(0u32, |value, &byte| value << 8 | byte as u32);
    for (line, (new, old)) in new.chunks_exact_mut(stride).zip(old.chunks_exact(stride)).enumerate().take(lines) {
        // (The surface's rows go top-down, a bottom-up section's lines up.)
        let y = if height > 0 { lines - 1 - line } else { line };
        // (A row's padding is no pixel's: it stays as it was.)
        new[width * size..].copy_from_slice(&old[width * size..]);
        for (x, (new, old)) in new.chunks_exact_mut(size).zip(old.chunks_exact(size)).take(width).enumerate() {
            let index = y * width + x;
            let undrawn = match drawn {
                Some(drawn) => drawn.get(index / 64).is_some_and(|word| word & (1 << (index % 64)) == 0),
                None => pixel(new) != pixel(old) && fields.rgb(pixel(new)) == fields.rgb(pixel(old)),
            };
            if undrawn {
                new.copy_from_slice(old);
            }
        }
    }
}

/// Run `draw` on the surface behind `hdc`. Returns `None` for DCs without a
/// surface (information contexts) or invalid handles.
/// EnumFontFamilies(Ex): call `callback(ENUMLOGFONTEX*, NEWTEXTMETRICEX*,
/// type, lparam)` for each font family (matching `filter`, a face name, if
/// given), with Unicode structures when `wide`.
pub fn enum_font_families(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    filter: Option<Vec<u8>>,
    callback: u32,
    lparam: u32,
    wide: bool,
) -> u32 {
    let filter = filter.filter(|face| !face.is_empty()).map(|face| face.to_ascii_lowercase());
    // (face, pitch-and-family, type) — TRUETYPE_FONTTYPE 4, RASTER 1.
    let mut families: Vec<(Vec<u8>, u8, u32)> = [
        (&b"Arial"[..], 0x22, 4),
        (b"Courier New", 0x31, 4),
        (b"MS Sans Serif", 0x22, 1),
        (b"Times New Roman", 0x12, 4),
        (b"System", 0x22, 1),
        (b"Wingdings", 0x02, 4),
    ]
    .into_iter()
    .map(|(face, pitch, kind)| (face.to_vec(), pitch, kind))
    .collect();
    // TrueType families beyond these: fonts a program added, and any
    // family of the fonts folder asked for by name.
    for face in crate::win32::ttfont::more_families(ctx, filter.as_deref()) {
        if !families.iter().any(|(known, _, _)| known.eq_ignore_ascii_case(&face)) {
            families.push((face, 0x22, 4));
        }
    }
    let buffer = ctx.shared.borrow_mut().heap.alloc(512).unwrap_or(0);
    if buffer == 0 {
        return 0;
    }
    let widen = |bytes: &[u8]| -> Vec<u8> { bytes.iter().flat_map(|&b| [b, 0]).collect() };
    let mut result = 1;
    for (face, pitch, kind) in families {
        let face = &face[..];
        if filter.as_ref().is_some_and(|filter| face.to_ascii_lowercase() != *filter) {
            continue;
        }
        let font = LogFont {
            height: 16,
            width: 7,
            escapement: 0,
            weight: 400,
            italic: false,
            underline: false,
            strike: false,
            charset: 0,
            pitch,
            quality: 0,
            face: face.to_vec(),
        };
        let logfont = logfont_bytes(&font);
        let mut full = face.to_vec();
        full.resize(64, 0);
        let mut style = b"Regular".to_vec();
        style.resize(32, 0);
        let mut tm = textmetric_bytes(&font);
        let (elf, tm, tm_offset) = if wide {
            // ENUMLOGFONTEXW: LOGFONTW, then full name, style and script.
            let mut elf = logfont[..28].to_vec();
            elf.extend(widen(&logfont[28..60]));
            elf.extend(widen(&full));
            elf.extend(widen(&style));
            elf.resize(348, 0);
            // TEXTMETRICW has WCHAR first/last/default/break characters.
            let mut wide_tm = tm[..44].to_vec();
            wide_tm.extend(widen(&tm[44..48]));
            wide_tm.extend_from_slice(&tm[48..53]);
            wide_tm.resize(100, 0);
            (elf, wide_tm, 352)
        } else {
            let mut elf = logfont;
            elf.extend_from_slice(&full);
            elf.extend_from_slice(&style);
            elf.resize(156, 0);
            tm.extend_from_slice(&[0u8; 24]);
            tm.truncate(80);
            (elf, tm, 160)
        };
        let _ = memory.write_bytes(buffer, &elf);
        let _ = memory.write_bytes(buffer + tm_offset, &tm);
        let lparam = crate::win32::x64::whole(ctx, lparam);
        match memory.call_guest_wide(callback, &[u64::from(buffer), u64::from(buffer + tm_offset), u64::from(kind), lparam]) {
            Some(value) => {
                let value = value as u32;
                result = value;
                if value == 0 {
                    break;
                }
            }
            None => break,
        }
    }
    ctx.shared.borrow_mut().heap.free(buffer);
    result
}

pub fn with_dc<R>(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    draw: impl FnOnce(&mut Target<'_>, &DrawCtx) -> R,
) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    // (A drawing call may read what is there too: a GL window's layer
    // goes into the surface first.)
    flatten_for_dc(shared, hdc, false);
    let before = draw_on_screen(shared, hdc);
    let resolved = resolve(shared, hdc)?;
    if let Some(handle) = resolved.dib {
        sync_in(memory, shared, handle);
        track_drawing(shared, handle);
    }
    let mut surface = take_surface(shared, resolved.key)?;
    let result = {
        let mut target = Target {
            surface: &mut surface,
            clip: &resolved.clip,
        };
        draw(&mut target, &resolved.ctx)
    };
    put_surface(shared, resolved.key, surface);
    drawn_on_screen(shared, before);
    if let Some(handle) = resolved.dib {
        sync_out(memory, shared, handle);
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
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    flatten_for_dc(shared, hdc, false);
    let resolved = resolve(shared, hdc)?;
    let (x, y) = resolved.ctx.pt(x, y);
    if !resolved.clip.contains(x, y) {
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

fn read_points(memory: &mut dyn GuestMemory, va: u32, count: u32) -> Vec<(i32, i32)> {
    let count = count.min(1 << 16) as usize;
    let bytes = memory.read_bytes(va, count * 8).unwrap_or_default();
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
    if va == 0 {
        return None;
    }
    let bytes = memory.read_bytes(va, 16)?;
    let v = |i: usize| i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    Some(Rect::new(v(0), v(4), v(8), v(12)))
}

pub fn write_rect(memory: &mut dyn GuestMemory, va: u32, rect: Rect) -> Option<()> {
    if va == 0 {
        return None;
    }
    let mut bytes = Vec::with_capacity(16);
    for value in [rect.left, rect.top, rect.right, rect.bottom] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    memory.write_bytes(va, &bytes)
}

fn write_point(memory: &mut dyn GuestMemory, va: u32, point: (i32, i32)) {
    if va != 0 {
        let _ = memory.write_u32(va, point.0 as u32);
        let _ = memory.write_u32(va + 4, point.1 as u32);
    }
}

/// Stroke a polyline of surface points with the DC pen: its width,
/// dashes, caps, joins and brush (`gdipen`).
pub fn stroke_polyline(target: &mut Target<'_>, ctx: &DrawCtx, points: &[(i32, i32)], closed: bool) {
    gdipen::stroke(target, &ctx.pen, points, closed);
}

/// [`stroke_polyline`] of logical points. In GM_ADVANCED a solid wide
/// pen widens them where the world transform puts them, fractions kept
/// in sixteenths, as Windows does (#1036: from 2,4 under twice the size
/// and a quarter over, a 2-wide line is rows 8 and 9); GM_COMPATIBLE
/// rounds them to device pixels first (in a 0.75 mapping, 2,4 is 2,3).
/// A one-pixel solid pen there draws between the fractional points too
/// (#1079, [`gdipen::thin_fixed`]).
pub fn stroke_logical(target: &mut Target<'_>, ctx: &DrawCtx, logical: &[(i32, i32)], closed: bool) {
    stroke_logical_as(target, ctx, logical, closed, false);
}

/// [`stroke_logical`]; `line_to` for LineTo, whose ends under a world
/// transform that only moves are its whole pixels (the move's fraction
/// dropped; measured, caps1081-world: Polyline keeps it).
fn stroke_logical_as(target: &mut Target<'_>, ctx: &DrawCtx, logical: &[(i32, i32)], closed: bool, line_to: bool) {
    if ctx.attrs.advanced && !ctx.attrs.mirrored() && logical.len() >= 2 {
        let to16 = |(x, y): (i32, i32)| {
            let (dx, dy) = ctx.attrs.lp_to_dp_exact(x, y);
            (((dx + ctx.origin.0 as f64) * 16.0 + 0.5).floor() as i32, ((dy + ctx.origin.1 as f64) * 16.0 + 0.5).floor() as i32)
        };
        if ctx.pen.region && ctx.pen.width > 1 && ctx.pen.dashes.is_empty() {
            let points: Vec<gdipen::fixed::P16> = logical
                .iter()
                .map(|&(x, y)| {
                    let (dx, dy) = ctx.attrs.lp_to_dp_exact(x, y);
                    (((dx + ctx.origin.0 as f64) * 16.0).round() as i32, ((dy + ctx.origin.1 as f64) * 16.0).round() as i32)
                })
                .collect();
            if gdipen::stroke_fixed(target, &ctx.pen, &points, closed) {
                return;
            }
        } else if !ctx.pen.region {
            let w = &ctx.attrs.world;
            let moves_only = w[0] == 1.0 && w[1] == 0.0 && w[2] == 0.0 && w[3] == 1.0;
            let mut points: Vec<gdipen::fixed::P16> = logical.iter().map(|&p| to16(p)).collect();
            if line_to && moves_only {
                points = points.into_iter().map(|(x, y)| (x.div_euclid(16) * 16, y.div_euclid(16) * 16)).collect();
            }
            if closed {
                points.push(points[0]);
            }
            if points.iter().any(|p| p.0 % 16 != 0 || p.1 % 16 != 0) && gdipen::thin_fixed(target, &ctx.pen, &points) {
                return;
            }
        }
    }
    let device: Vec<(i32, i32)> = logical.iter().map(|&(x, y)| ctx.pt(x, y)).collect();
    stroke_polyline(target, ctx, &device, closed);
}

/// Rectangle with a pen drawn through a region (geometric or wide), as
/// Windows does (Wine's dibdrv_Rectangle): the outline is the four
/// sides joined as the pen joins them (a wide plain pen's corners are
/// round), going round the way SetArcDirection says, and the brush
/// fills what is inside it and not under the pen.
fn draw_rect_region(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect) {
    let pen = &ctx.pen;
    let mut rect = rect.normalized();
    if rect.is_empty() {
        return;
    }
    if pen.style == gdipen::PS_INSIDEFRAME {
        rect.left += pen.width / 2;
        rect.top += pen.width / 2;
        rect.right -= (pen.width - 1) / 2;
        rect.bottom -= (pen.width - 1) / 2;
    }
    rect.right -= 1;
    rect.bottom -= 1;
    let (l, t, r, b) = (rect.left, rect.top, rect.right, rect.bottom);
    // AD_CLOCKWISE from the bottom right, else anticlockwise from the
    // top right.
    let points = if ctx.attrs.arc_direction == 2 { [(r, b), (l, b), (l, t), (r, t)] } else { [(r, t), (l, t), (l, b), (r, b)] };
    let mut outline = gdipen::Coverage::default();
    gdipen::outline(pen, &points, true, &mut outline);
    if !ctx.fill.is_null() {
        let inside = outline.outside_in(Rect::new(l, t, r, b));
        target.fill_spans(&inside, &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
    }
    gdipen::paint(target, pen, &outline);
}

/// The screen's size in millimetres for `pixels` at 96 DPI, rounded
/// (HORZSIZE and VERTSIZE: 1024 x 768 is 271 x 203 on Windows, #1039).
pub fn screen_mm(pixels: i32) -> i32 {
    (pixels * 254 + 480) / 960
}

/// The same in micrometres, cut down (an enhanced metafile's
/// szlMicrometers: 1024 x 768 is 270933 x 203200 on Windows, #1039).
pub fn screen_um(pixels: i32) -> u32 {
    (pixels.max(0) as u32 * 25400) / 96
}

/// An extended cosmetic pen: always one pixel wide.
fn cosmetic_ext(pen: &Pen) -> bool {
    pen.ext.is_some() && pen.style & gdipen::PS_TYPE_MASK != gdipen::PS_GEOMETRIC
}

/// A Rectangle with the null pen (#1036), measured in caps1032b
/// `world` and the #658 clipboard pictures. Its corners are transformed
/// without rounding and kept in sixteenths:
///
/// - GM_ADVANCED: filled as a path is, a pixel in when its top left
///   corner is (under twice the size (2,2,15,11) fills 4..29 by 4..21,
///   under 0.75 times 2..11 by 2..8);
/// - a played enhanced metafile (GM_ADVANCED for its transform, the
///   records GM_COMPATIBLE's): the same of (l, t, r - 1, b - 1) (at half
///   the size from 8,6 9..14 by 7..10; at 16/31 by 12/23 10..15 by
///   8..11);
/// - GM_COMPATIBLE in a mapping: the right and bottom a device pixel in,
///   each side rounded to the nearest pixel, halves up (31 x 23 onto
///   48 x 24: 3..21 by 2..10, its bottom 11.5 less 1 rounding to 11).
fn null_pen_rect(target: &mut Target<'_>, ctx: &DrawCtx, r: [i32; 4]) {
    if ctx.fill.is_null() {
        return;
    }
    let corner = |x: i32, y: i32| {
        let (dx, dy) = ctx.attrs.lp_to_dp_exact(x, y);
        (((dx + ctx.origin.0 as f64) * 16.0).round() as i32, ((dy + ctx.origin.1 as f64) * 16.0).round() as i32)
    };
    let spans = if ctx.attrs.advanced {
        let (mut l, mut t, mut rt, mut bt) = (r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3]));
        if ctx.attrs.compat_shapes {
            rt -= 1;
            bt -= 1;
        }
        if rt < l || bt < t {
            (l, t, rt, bt) = (0, 0, 0, 0);
        }
        gdipen::fixed::fill(&[vec![corner(l, t), corner(rt, t), corner(rt, bt), corner(l, bt)]])
    } else {
        let (a, b) = (corner(r[0], r[1]), corner(r[2], r[3]));
        let px = |v: i32| (v + 8).div_euclid(16);
        let rect = Rect::new(px(a.0.min(b.0)), px(a.1.min(b.1)), px(a.0.max(b.0) - 16), px(a.1.max(b.1) - 16));
        (rect.top..rect.bottom).filter(|_| rect.right > rect.left).map(|y| (y, rect.left, rect.right)).collect()
    };
    target.fill_spans(&spans, &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
}

fn draw_rect_shape(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect) {
    if ctx.pen.region && !ctx.pen.null {
        draw_rect_region(target, ctx, rect);
        return;
    }
    let rect = rect.normalized();
    let w = if ctx.stroke.is_null() {
        0
    } else {
        ctx.stroke.width
    };
    if !ctx.fill.is_null() {
        let inner = if w > 0 {
            rect.inflate(
                -(w / 2).max(if w == 1 { 1 } else { 0 }),
                -(w / 2).max(if w == 1 { 1 } else { 0 }),
            )
        } else {
            rect
        };
        let inner = if w == 0 {
            Rect::new(rect.left, rect.top, rect.right - 1, rect.bottom - 1)
        } else {
            inner
        };
        target.fill_rect(
            inner,
            &ctx.fill,
            ctx.attrs.rop2,
            ctx.brush_origin(),
            ctx.mono,
        );
    }
    if w == 0 {
        return;
    }
    // A one-pixel cosmetic pen (wider ones are drawn through a region):
    // round the way SetArcDirection says, as its dashes show.
    let (l, t, r, b) = (rect.left, rect.top, rect.right - 1, rect.bottom - 1);
    let points = if ctx.attrs.arc_direction == 2 { [(r, b), (l, b), (l, t), (r, t)] } else { [(r, t), (l, t), (l, b), (r, b)] };
    stroke_polyline(target, ctx, &points, true);
}

/// A shape's rectangle as its outline is drawn (Wine's
/// `get_pen_device_rect`): None if it has no width or height; a
/// PS_INSIDEFRAME pen's outline is moved in by half its width.
fn pen_device_rect(ctx: &DrawCtx, rect: Rect) -> Option<Rect> {
    let mut rect = rect.normalized();
    if rect.left == rect.right || rect.top == rect.bottom {
        return None;
    }
    let w = ctx.pen.width;
    if ctx.pen.style == gdipen::PS_INSIDEFRAME {
        rect.left += w / 2;
        rect.top += w / 2;
        rect.right -= (w - 1) / 2;
        rect.bottom -= (w - 1) / 2;
    }
    Some(rect)
}

/// A region's spans, row by row.
fn region_spans(region: &Region) -> Vec<(i32, i32, i32)> {
    let mut spans = Vec::new();
    for r in &region.rects {
        for y in r.top.max(-gfx::ROWS_LARGEST)..r.bottom.min(gfx::ROWS_LARGEST) {
            spans.push((y, r.left, r.right));
        }
    }
    spans
}

/// Paint a shape as Wine's dibdrv does: `points` as a polyline of the DC
/// pen (closed or not) and `interior` with the brush. A pen drawn
/// through a region takes its pixels from the interior, and each is
/// painted once; any other pen draws over the painted interior.
fn paint_shape(target: &mut Target<'_>, ctx: &DrawCtx, points: &[(i32, i32)], close: bool, interior: Option<Vec<(i32, i32, i32)>>) {
    paint_figures(target, ctx, &[points], close, interior, false);
}

/// `paint_shape` of several polylines with one interior (PolyPolygon),
/// a wide pen's outline as Windows widens a polygon (#1032).
fn paint_shapes(target: &mut Target<'_>, ctx: &DrawCtx, figures: &[&[(i32, i32)]], close: bool, interior: Option<Vec<(i32, i32, i32)>>) {
    paint_figures(target, ctx, figures, close, interior, true);
}

fn paint_figures(target: &mut Target<'_>, ctx: &DrawCtx, figures: &[&[(i32, i32)]], close: bool, interior: Option<Vec<(i32, i32, i32)>>, widened: bool) {
    let pen = &ctx.pen;
    let interior = interior.filter(|_| !ctx.fill.is_null());
    if pen.region && !pen.null {
        let mut outline = gdipen::Coverage::default();
        for points in figures {
            if widened {
                gdipen::outline_widened(pen, points, close, &mut outline);
            } else {
                gdipen::outline(pen, points, close, &mut outline);
            }
        }
        if let Some(interior) = interior {
            target.fill_spans(&outline.uncovered(&interior), &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
        }
        gdipen::paint(target, pen, &outline);
    } else {
        if let Some(interior) = interior {
            target.fill_spans(&interior, &ctx.fill, ctx.attrs.rop2, ctx.brush_origin(), ctx.mono);
        }
        for points in figures {
            gdipen::stroke(target, pen, points, close);
        }
    }
}

fn draw_ellipse(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect) {
    // RoundRect with corners the size of the rectangle (dibdrv_Ellipse).
    let rect = rect.normalized();
    draw_round_rect(target, ctx, rect, rect.width(), rect.height());
}

/// RoundRect (and Ellipse) as Windows draws them (#316, Wine's
/// `dibdrv_RoundRect`): the outline is the ellipse trace of
/// `gdipen::round_rect_points` drawn as a closed polyline of the pen, so
/// a wide or geometric pen gives it its caps, joins and dashes; the
/// brush fills CreateRoundRectRgn's region of the same rectangle. Corners
/// of 2 pixels or less are a Rectangle.
fn draw_round_rect(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect, ew: i32, eh: i32) {
    let Some(pen_rect) = pen_device_rect(ctx, rect) else { return };
    let ew = ew.abs().min(pen_rect.width());
    let eh = eh.abs().min(pen_rect.height());
    if ew <= 2 || eh <= 2 {
        draw_rect_shape(target, ctx, rect);
        return;
    }
    let r = pen_rect;
    let points = gdipen::round_rect_points(r, ew, eh, ctx.attrs.arc_direction == 2);
    let interior = region_spans(&Region::round_rect(r.left, r.top, r.right + 1, r.bottom + 1, ew, eh));
    paint_shape(target, ctx, &points, true, Some(interior));
}

/// What Arc, ArcTo, Chord and Pie draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArcKind {
    /// From the current position to the arc, then the arc.
    To,
    Arc,
    /// Closed by a line, and filled.
    Chord,
    /// Closed through the centre, and filled.
    Pie,
}

/// Arc, ArcTo, Chord and Pie as Windows draws them (#316, Wine's
/// `draw_arc`): the arc's pixels of the ellipse in `rect` from the ray
/// through `start` to the ray through `end` (surface points), the way
/// SetArcDirection says, drawn as a polyline of the pen (with the line
/// from `from` for ArcTo, closed for Chord and Pie, through the centre
/// for Pie), and the brush filling the closed ones' polygon (WINDING).
fn draw_arc(target: &mut Target<'_>, ctx: &DrawCtx, rect: Rect, start: (i32, i32), end: (i32, i32), kind: ArcKind, from: (i32, i32)) {
    let Some(r) = pen_device_rect(ctx, rect) else { return };
    let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
    let mut points = Vec::new();
    if kind == ArcKind::To {
        points.push(from);
    }
    points.extend(gdipen::arc_points(ctx.attrs.arc_direction == 2, r, (start.0 - cx, start.1 - cy), (end.0 - cx, end.1 - cy)));
    if kind == ArcKind::Pie {
        points.push((cx, cy));
    }
    if points.len() < 2 {
        return;
    }
    let closed = matches!(kind, ArcKind::Chord | ArcKind::Pie);
    let interior = closed.then(|| gfx::polygon_spans(&points, true));
    paint_shape(target, ctx, &points, closed, interior);
}

/// Where ArcTo leaves the current position: on the ellipse of the
/// logical rectangle, on the ray to `end` (Wine's NtGdiArcInternal).
pub fn arc_end(left: i32, top: i32, right: i32, bottom: i32, end: (i32, i32)) -> Option<(i32, i32)> {
    let (width, height) = ((right - left).abs() as f64, (bottom - top).abs() as f64);
    if width == 0.0 || height == 0.0 {
        return None;
    }
    let (xr, yr) = (width / 2.0, height / 2.0);
    let xc = if right > left { left as f64 + xr } else { right as f64 + xr };
    let yc = if bottom > top { top as f64 + yr } else { bottom as f64 + yr };
    let angle = ((end.1 as f64 - yc) / height).atan2((end.0 as f64 - xc) / width);
    Some((gdi_round(xc + angle.cos() * xr), gdi_round(yc + angle.sin() * yr)))
}

/// GDI_ROUND: to the nearest, halves up.
fn gdi_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

/// AngleArc's start and sweep angles (degrees): on the stack from 32-bit
/// and x64 code (the fifth and sixth parameters), in S0 and S1 from ARM64
/// code.
pub fn angle_arc_floats(memory: &mut dyn GuestMemory, args: &[u32]) -> (f32, f32) {
    let arg = |i: usize| f32::from_bits(args.get(i).copied().unwrap_or(0));
    if memory.ptr_size() == 8 && memory.is_arm64() {
        (f32::from_bits(memory.xmm(0) as u32), f32::from_bits(memory.xmm(1) as u32))
    } else {
        (arg(4), arg(5))
    }
}

/// AngleArc's arc: where it starts and ends on the circle of `radius`
/// round `center` (logical units, GDI_ROUND), as Wine's nulldrv_AngleArc
/// works them out for the ArcTo it draws.
pub fn angle_arc_points(center: (i32, i32), radius: u32, start: f32, sweep: f32) -> ((i32, i32), (i32, i32)) {
    let at = |deg: f64| {
        let a = deg * core::f64::consts::PI / 180.0;
        (gdi_round(center.0 as f64 + a.cos() * radius as f64), gdi_round(center.1 as f64 - a.sin() * radius as f64))
    };
    (at(start as f64), at((start + sweep) as f64))
}

/// Draw a run of text at surface position `(x, y)` (top-left of the cell)
/// honouring the background mode. Returns the width drawn.
pub fn text_run(
    target: &mut Target<'_>,
    ctx: &DrawCtx,
    x: i32,
    y: i32,
    text: &[u8],
    dx: Option<&[i32]>,
    opaque_rect: Option<Rect>,
) -> i32 {
    text_run_rising(target, ctx, x, y, text, dx, &[], opaque_rect)
}

/// ExtTextOut's lpDx as read (`pdy`: ETO_PDY's pairs): the x of each
/// character, and how far up the pen moves after each (empty without
/// ETO_PDY).
pub fn split_pdy(read: Option<Vec<i32>>, pdy: bool) -> (Option<Vec<i32>>, Vec<i32>) {
    match read {
        Some(pairs) if pdy => (Some(pairs.iter().step_by(2).copied().collect()), pairs.iter().skip(1).step_by(2).copied().collect()),
        other => (other, Vec::new()),
    }
}

/// `text_run`, the pen moved up by `rises[i]` after character i
/// (ExtTextOut's ETO_PDY; y up).
#[allow(clippy::too_many_arguments)]
pub fn text_run_rising(
    target: &mut Target<'_>,
    ctx: &DrawCtx,
    x: i32,
    y: i32,
    text: &[u8],
    dx: Option<&[i32]>,
    rises: &[i32],
    opaque_rect: Option<Rect>,
) -> i32 {
    let face = ctx.face;
    let width = match dx {
        Some(widths) => widths.iter().take(text.len()).sum(),
        None => face.text_width(text) + ctx.attrs.char_extra * text.len() as i32,
    };
    if ctx.attrs.bk_mode == 2 && opaque_rect.is_none() {
        // (One wider on a mirrored DC, as Windows: #828.)
        target.fill_rect(
            Rect::new(x, y, x + width + mirror::opaque_extra(&ctx.attrs), y + face.height),
            &Fill::Solid(ctx.bk_color()),
            gfx::R2_COPYPEN,
            (0, 0),
            ctx.mono,
        );
    }
    let mut pen_x = x;
    let mut lift = 0;
    for (index, byte) in text.iter().enumerate() {
        gfx::draw_text(target, face, pen_x, y - lift, &[*byte], ctx.text_color(), false);
        lift += rises.get(index).copied().unwrap_or(0);
        if ctx.font.italic {
            // Built-in faces are upright; italic requests render upright.
        }
        pen_x += match dx {
            Some(widths) => widths.get(index).copied().unwrap_or(face.advance(*byte)),
            None => face.advance(*byte) + ctx.attrs.char_extra,
        };
    }
    if ctx.font.underline {
        let uy = y + face.ascent + 1;
        for px in x..x + width {
            target.plot(px, uy, ctx.text_color(), gfx::R2_COPYPEN);
        }
    }
    if ctx.font.strike {
        let sy = y + face.ascent * 2 / 3;
        for px in x..x + width {
            target.plot(px, sy, ctx.text_color(), gfx::R2_COPYPEN);
        }
    }
    width
}

/// Text extent of `text` in the DC's font: as TrueType when the font
/// names a TrueType family (`ttfont::names_truetype`), else in its bitmap
/// face.
pub fn text_extent(ctx: &ApiContext, hdc: u32, text: &[u8]) -> (i32, i32) {
    if crate::win32::ttfont::is_truetype(ctx, hdc) {
        if let Some((advances, height)) = crate::win32::ttfont::linked_advances(ctx, hdc, &crate::win32::unicode::ansi_to_wide(text)) {
            return (advances.iter().sum(), height);
        }
    }
    let shared = ctx.shared.borrow();
    let attrs = shared
        .gdi
        .dcs
        .get(&hdc)
        .map(|dc| dc.attrs.clone())
        .unwrap_or_default();
    let face = shared.gdi.font(attrs.font).face();
    (
        face.text_width(text) + attrs.char_extra * text.len() as i32,
        face.height,
    )
}

/// A line of text drawn at a logical point (the top left of its cell) in
/// the DC's font, by USER's text functions: as TrueType (an ExtTextOut,
/// clipped to `clip` when given) or in the bitmap face.
pub fn text_line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>) {
    text_line_dir(ctx, memory, hdc, x, y, units, clip, false);
}

/// `text_line` in a paragraph right to left when `rtl` (DrawText's
/// DT_RTLREADING: its lines drawn as ExtTextOut with ETO_RTLREADING).
#[allow(clippy::too_many_arguments)]
pub fn text_line_dir(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>, rtl: bool) {
    // (A mirrored DC's line is a right-to-left paragraph, and
    // DT_RTLREADING turns it back: `rtlrun`, #843.)
    let mirrored = ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    let reordered = rtlrun::line(mirrored, rtl, units);
    let rtl = rtlrun::reading(mirrored, rtl, units);
    let units = reordered.as_deref().unwrap_or(units);
    if let Some((_, mut attrs)) = crate::win32::ttfont::truetype_dc(ctx, hdc) {
        // From the cell's top left, the current position left alone.
        attrs.text_align = 0;
        let mut options = if clip.is_some() { crate::win32::ttfont::ETO_CLIPPED } else { 0 };
        if rtl {
            options |= crate::win32::lpk::ETO_RTLREADING;
        }
        crate::win32::ttfont::text_out(ctx, memory, hdc, &attrs, x, y, options, clip, units, None);
        return;
    }
    if crate::win32::ttfont::bitmap_goes_wide(units, rtl) {
        // The bitmap face, and TrueType for what it lacks.
        mixed::line_dir(ctx, memory, hdc, x, y, units, clip, rtl);
        return;
    }
    let bytes = crate::win32::unicode::wide_to_ansi(units);
    with_dc(ctx, memory, hdc, |target, dctx| {
        let device_clip = clip.map(|r| target.clip.intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)));
        let clip = device_clip.unwrap_or_else(|| target.clip.clone());
        let mut sub = Target { surface: target.surface, clip: &clip };
        // (On a mirrored DC the run ends at the mirrored point, as
        // ExtTextOut's, #811: from it, it ran off the DC's right edge.)
        let width = dctx.face.text_width(&bytes) + dctx.attrs.char_extra * bytes.len() as i32;
        let (sx, sy) = dctx.text_left(x, y, 0, width);
        text_run(&mut sub, dctx, sx, sy, &bytes, None, None);
    });
}

/// How DrawText measures its lines: the DC's TrueType font, or its
/// bitmap face.
enum LineFont {
    /// The face, and the DC (for text past it, `mixed`).
    Bitmap(&'static FontFace, u32),
    TrueType(crate::win32::ttfont::Font, DcAttrs),
}

/// SCRIPT_CONTROL's fMergeNeutralItems, which DrawText and an edit
/// control shape their lines with: the punctuation, spaces and digits of
/// a left-to-right line are in its letters' item, and the font's
/// kerning reaches them (#964; Windows Server 2025 and 2022, run
/// 50497184524, scripts/windows-oracle/text964.c: DT_CALCRECT's width
/// and an edit's places are ScriptStringAnalyse's with it for each of 33
/// texts, "Ty." 19 where it is 21 without).
pub const MERGE_NEUTRAL_ITEMS: u32 = 1 << 24;

impl LineFont {
    fn of(ctx: &ApiContext, hdc: u32) -> LineFont {
        if let Some((font, attrs)) = crate::win32::ttfont::truetype_dc(ctx, hdc) {
            return LineFont::TrueType(font, attrs);
        }
        let shared = ctx.shared.borrow();
        let attrs = shared.gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone()).unwrap_or_default();
        LineFont::Bitmap(shared.gdi.font(attrs.font).face(), hdc)
    }

    /// Each code unit's advance.
    fn advances(&self, ctx: &ApiContext, units: &[u16]) -> Vec<i32> {
        match self {
            LineFont::Bitmap(_, hdc) if crate::win32::ttfont::beyond_bitmap(units) => {
                mixed::advances_on_dc(ctx, *hdc, units).map(|(advances, _)| advances).unwrap_or_else(|| vec![0; units.len()])
            }
            LineFont::Bitmap(face, _) => crate::win32::unicode::wide_to_ansi(units).iter().map(|&b| face.advance(b)).collect(),
            LineFont::TrueType(font, attrs) => {
                let linked = crate::win32::ttfont::link_on_dc(ctx, attrs, font, units);
                crate::win32::ttfont::unit_advances(&linked, attrs, units)
            }
        }
    }

    fn width(&self, ctx: &ApiContext, units: &[u16]) -> i32 {
        match self {
            LineFont::Bitmap(face, _) if !crate::win32::ttfont::beyond_bitmap(units) => face.text_width(&crate::win32::unicode::wide_to_ansi(units)),
            _ => match self.line(ctx, units, None, false) {
                Some(line) => line.width(),
                None => self.advances(ctx, units).iter().sum(),
            },
        }
    }

    /// A line as DrawText draws and measures it in a TrueType font: every
    /// line shaped as Uniscribe's ScriptStringAnalyse(SSA_GLYPHS |
    /// SSA_FALLBACK) shapes it with SCRIPT_CONTROL's fMergeNeutralItems
    /// (`MERGE_NEUTRAL_ITEMS`), plain Latin text too, with the font's
    /// kerning and ligatures; the prefixed character (`prefix`, its
    /// place in `units`) with a hidden '&' before it as SSA_HOTKEY has
    /// one (`prefixed`). None on a bitmap face, with
    /// SetTextCharacterExtra's spacing, or when no shaper is registered:
    /// then a character after another, as TextOut.
    ///
    /// Measured on Windows (#853, run 50334625634, scripts/windows-oracle/
    /// uspprobe.c's `kern` lines): in DejaVu Sans DrawTextW of "File",
    /// with DT_NOPREFIX or without, is not TextOutW's pixels (ink
    /// 11..48 against 11..50) but ScriptStringOut's, and DT_CALCRECT
    /// gives 39 where GetTextExtentPoint32W gives 41 (F kerned to i);
    /// "AV" 30 for 32, "To" 25 for 29; "office" is drawn with the ffi
    /// ligature, and in Carlito is 73 wide for 74. In Tahoma, which
    /// kerns none of these, and in the System font, DrawTextW's pixels
    /// are TextOutW's.
    fn line(&self, ctx: &ApiContext, units: &[u16], prefix: Option<usize>, rtl: bool) -> Option<crate::win32::lpk::Line> {
        let LineFont::TrueType(font, attrs) = self else { return None };
        if units.is_empty() || attrs.char_extra != 0 {
            return None;
        }
        // (A mirrored DC's plain text is a right-to-left paragraph, and
        // DT_RTLREADING turns it back: #843, `rtlrun::paragraph`.)
        let rtl = rtlrun::paragraph(attrs.mirrored(), rtl, units);
        let (text, hidden) = prefixed(units, prefix);
        let linked = crate::win32::ttfont::link_on_dc(ctx, attrs, font, &text);
        let how = crate::win32::lpk::Shaping { rtl, force: true, hidden: hidden.as_deref(), control: MERGE_NEUTRAL_ITEMS, ..Default::default() };
        crate::win32::lpk::shape_with(&linked, &text, &how)
    }

    /// A line as DrawText draws it (`text_line_dir`) when it is shaped
    /// (`lpk`): its glyphs from the left, the cluster (first code unit)
    /// each is of and its advance. None when it is drawn a character
    /// after another in logical order.
    fn shaped(&self, ctx: &ApiContext, units: &[u16], rtl: bool) -> Option<(Vec<usize>, Vec<i32>)> {
        let options = if rtl { crate::win32::lpk::ETO_RTLREADING } else { 0 };
        match self {
            LineFont::Bitmap(_, hdc) if crate::win32::ttfont::bitmap_goes_wide(units, rtl) => {
                let (mixed, _) = mixed::layout_on_dc_dir(ctx, *hdc, units, Some(rtl))?;
                mixed.shaped.is_some().then_some((mixed.starts, mixed.advances))
            }
            LineFont::Bitmap(..) => None,
            LineFont::TrueType(font, attrs) => {
                let mut attrs = attrs.clone();
                attrs.text_align = 0;
                let linked = crate::win32::ttfont::link_on_dc(ctx, &attrs, font, units);
                let line = crate::win32::ttfont::shaped_line(&linked, &attrs, units, options, None)?;
                Some((line.owners, line.advances))
            }
        }
    }

    /// The line height and the ascent.
    fn cell(&self) -> (i32, i32) {
        match self {
            LineFont::Bitmap(face, _) => (face.height, face.ascent),
            LineFont::TrueType(font, _) => {
                let tm = font.text_metrics();
                (tm.height, tm.ascent)
            }
        }
    }
}

/// A DrawText line with its prefix put back: a '&' before the prefixed
/// character (`prefix`, its place in `units`), and which code units are
/// that hidden prefix (none without one).
pub fn prefixed(units: &[u16], prefix: Option<usize>) -> (Vec<u16>, Option<Vec<bool>>) {
    match prefix.filter(|&p| p < units.len()) {
        Some(p) => {
            let mut text = units.to_vec();
            text.insert(p, u16::from(b'&'));
            let mut hidden = vec![false; text.len()];
            hidden[p] = true;
            (text, Some(hidden))
        }
        None => (units.to_vec(), None),
    }
}

/// Where DrawText's prefix underline goes in a shaped line whose
/// hidden prefix is code unit `prefix` (`prefixed`): its left, from the
/// line's, and width. From the prefix's leading edge to the prefixed
/// character's trailing one, as Uniscribe's SSA_HOTKEY underlines
/// (Windows, #853 and #850, run 50334625634: ScriptStringOut with
/// SSA_HOTKEY draws DrawTextW's very pixels for every string tried),
/// and for a right-to-left letter a pixel to the right
/// (`lpk::underline_span`).
pub fn prefix_underline(line: &crate::win32::lpk::Line, text: &[u16], prefix: usize) -> Option<(i32, i32)> {
    let (a, b) = (line.edges.get(prefix)?.0, line.edges.get(prefix + 1)?.1);
    let code = crate::win32::fontlink::code_points(&text[prefix + 1..]).first().map_or(0, |p| p.1);
    Some(crate::win32::lpk::underline_span((a.min(b), (a - b).abs()), code))
}

/// Win32 `DrawTextA`, shared with USER32. Returns the text height.
pub fn draw_text_api(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    text: &[u8],
    rect_va: u32,
    format: u32,
) -> i32 {
    draw_text_wide(ctx, memory, hdc, &crate::win32::unicode::ansi_to_wide(text), rect_va, format)
}

/// Win32 `DrawTextW`: the lines measured and drawn in the DC's font (as
/// TrueType when it names a TrueType family, else in its bitmap face).
/// Returns the text height.
pub fn draw_text_wide(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    text: &[u16],
    rect_va: u32,
    format: u32,
) -> i32 {
    const DT_CENTER: u32 = 0x1;
    const DT_RIGHT: u32 = 0x2;
    const DT_VCENTER: u32 = 0x4;
    const DT_BOTTOM: u32 = 0x8;
    const DT_WORDBREAK: u32 = 0x10;
    const DT_SINGLELINE: u32 = 0x20;
    const DT_EXPANDTABS: u32 = 0x40;
    const DT_NOCLIP: u32 = 0x100;
    const DT_CALCRECT: u32 = 0x400;
    const DT_NOPREFIX: u32 = 0x800;
    // The paragraph right to left (each line as ExtTextOut with
    // ETO_RTLREADING draws it); DT_LEFT, DT_CENTER and DT_RIGHT place
    // the lines as they say whatever the reading order.
    const DT_RTLREADING: u32 = 0x20000;
    const NL: u16 = b'\n' as u16;
    const CR: u16 = b'\r' as u16;
    const AMP: u16 = b'&' as u16;
    const TAB: u16 = b'\t' as u16;
    const SPACE: u16 = b' ' as u16;
    let Some(rect) = read_rect(memory, rect_va) else {
        return 0;
    };
    let font = LineFont::of(ctx, hdc);
    // Split into lines, honouring prefixes and word breaks.
    let mut lines: Vec<(Vec<u16>, Option<usize>)> = Vec::new();
    let raw_lines: Vec<&[u16]> = if format & DT_SINGLELINE != 0 {
        vec![text]
    } else {
        text.split(|unit| *unit == NL).collect()
    };
    let max_width = rect.width().max(1);
    for raw in raw_lines {
        let raw: Vec<u16> = raw.iter().copied().filter(|unit| *unit != CR).collect();
        let mut clean = Vec::new();
        let mut underline = None;
        let mut index = 0;
        while index < raw.len() {
            let unit = raw[index];
            if unit == AMP && format & DT_NOPREFIX == 0 {
                if raw.get(index + 1) == Some(&AMP) {
                    clean.push(AMP);
                    index += 2;
                    continue;
                }
                underline = Some(clean.len());
                index += 1;
                continue;
            }
            if unit == TAB && format & DT_EXPANDTABS != 0 {
                clean.extend_from_slice(&[SPACE; 8]);
            } else {
                clean.push(unit);
            }
            index += 1;
        }
        if format & DT_WORDBREAK != 0 && format & DT_SINGLELINE == 0 {
            let mut current: Vec<u16> = Vec::new();
            for word in clean.split(|unit| *unit == SPACE) {
                let candidate = if current.is_empty() {
                    word.to_vec()
                } else {
                    [current.as_slice(), &[SPACE], word].concat()
                };
                if font.width(ctx, &candidate) > max_width && !current.is_empty() {
                    lines.push((std::mem::take(&mut current), None));
                    current = word.to_vec();
                } else {
                    current = candidate;
                }
            }
            lines.push((current, underline));
        } else {
            lines.push((clean, underline));
        }
    }
    let (line_height, ascent) = font.cell();
    let total_height = line_height * lines.len().max(1) as i32;
    if format & DT_CALCRECT != 0 {
        let width = lines
            .iter()
            .map(|(line, _)| font.width(ctx, line))
            .max()
            .unwrap_or(0);
        let mut out = rect;
        out.right = out.left + width;
        out.bottom = out.top + total_height;
        let _ = write_rect(memory, rect_va, out);
        return total_height;
    }
    let mut y = rect.top;
    if format & DT_SINGLELINE != 0 {
        if format & DT_VCENTER != 0 {
            y = rect.top + (rect.height() - line_height) / 2;
        } else if format & DT_BOTTOM != 0 {
            y = rect.bottom - line_height;
        }
    }
    let x_of = |width: i32| {
        if format & DT_CENTER != 0 {
            rect.left + (rect.width() - width) / 2
        } else if format & DT_RIGHT != 0 {
            rect.right - width
        } else {
            rect.left
        }
    };
    // Where a prefixed character's underline goes: its left and width.
    // In a shaped line (a complex script, or DT_RTLREADING's right to
    // left runs), under its cluster's glyphs where they are drawn (#820).
    // (Plain text on a mirrored DC is not the language pack's: `rtlrun`.)
    let rtl = format & DT_RTLREADING != 0;
    let dc_mirrored = ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    let underline_at = |line: &[u16], position: usize| -> Option<(i32, i32)> {
        if position >= line.len() {
            return None;
        }
        // A TrueType font's line: shaped with its hidden prefix.
        if let Some(shaped) = font.line(ctx, line, Some(position), rtl) {
            let (text, _) = prefixed(line, Some(position));
            return prefix_underline(&shaped, &text, position);
        }
        if let Some((owners, advances)) = font.shaped(ctx, line, rtlrun::reading(dc_mirrored, rtl, line)) {
            let code = crate::win32::fontlink::code_points(&line[position..]).first().map_or(0, |p| p.1);
            return crate::win32::lpk::cluster_span(&owners, &advances, position).map(|span| crate::win32::lpk::underline_span(span, code));
        }
        let advances = font.advances(ctx, line);
        Some((advances[..position].iter().sum(), advances[position]))
    };
    // On a metafile DC each line is an ExtTextOut, clipped to the
    // rectangle unless DT_NOCLIP, and a prefixed letter's underline a
    // line of a pen, as Wine's DrawTextExW writes them (#301).
    if crate::win32::emfdc::is_recording(ctx, hdc) {
        let clip = (format & DT_NOCLIP == 0).then_some([rect.left, rect.top, rect.right, rect.bottom]);
        let mut line_y = y;
        for (line, underline) in &lines {
            let x = x_of(font.width(ctx, line));
            crate::win32::emfdc::record_text_line(ctx, memory, hdc, x, line_y, clip, &crate::win32::unicode::wide_to_ansi(line));
            if let Some((left, width)) = underline.and_then(|p| underline_at(line, p)) {
                crate::win32::emfdc::record_underline(ctx, memory, hdc, x + left, x + left + width, line_y + ascent + 1);
            }
            line_y += line_height;
        }
        return total_height;
    }
    let clip = (format & DT_NOCLIP == 0).then_some(rect);
    // (On a mirrored DC a line is the exact mirror image of an unmirrored
    // DC's, where TextOut alone is one to the left: as Windows, #828.)
    let mirror_shift = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| mirror::draw_text_shift(&dc.attrs));
    let mut line_y = y;
    for (line, underline) in &lines {
        // A TrueType font's line as Uniscribe shapes it (`LineFont::line`),
        // its prefix hidden in it; else as TextOut draws it.
        let shaped = font.line(ctx, line, underline.filter(|&p| p < line.len()), rtl);
        let line_width = shaped.as_ref().map_or_else(|| font.width(ctx, line), |l| l.width());
        let x = x_of(line_width) + mirror_shift;
        match (&shaped, &font) {
            (Some(shaped), LineFont::TrueType(_, attrs)) => {
                // From the cell's top left, the current position left alone.
                let mut attrs = attrs.clone();
                attrs.text_align = 0;
                let run = crate::win32::ttfont::layout_shaped(shaped, &attrs, x, line_y);
                let options = if clip.is_some() { crate::win32::ttfont::ETO_CLIPPED } else { 0 };
                crate::win32::ttfont::draw_run(ctx, memory, hdc, options, clip, &run);
            }
            _ => text_line_dir(ctx, memory, hdc, x, line_y, line, clip, rtl),
        }
        let under = underline.and_then(|p| match &shaped {
            Some(shaped) if p < line.len() => prefix_underline(shaped, &prefixed(line, Some(p)).0, p),
            _ => underline_at(line, p),
        });
        if let Some((left, width)) = under {
            with_dc(ctx, memory, hdc, |target, dctx| {
                let device_clip = match clip {
                    Some(r) => target.clip.intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)),
                    None => target.clip.clone(),
                };
                let mut sub = Target { surface: target.surface, clip: &device_clip };
                // (Under the letter where a mirrored DC draws it: its
                // glyphs are not reflected, the line's run starts at its
                // device left, #811.)
                let (run_left, sy) = dctx.text_left(x, line_y + ascent + 1, 0, line_width);
                let sx = run_left + left;
                for px in sx..sx + width {
                    sub.plot(px, sy, dctx.text_color(), gfx::R2_COPYPEN);
                }
            });
        }
        line_y += line_height;
    }
    total_height
}

/// The width of one line as DrawTextW(DT_SINGLELINE | DT_NOPREFIX |
/// DT_CALCRECT) measures it in the font selected into `hdc`: a TrueType
/// font's with its kerning and ligatures (`LineFont::line`), which
/// GetTextExtentPoint32W's (`ttfont::wide_text_width`) has not. What a
/// control that draws its label with DrawText sizes it by (#866).
pub fn draw_text_line_width(ctx: &ApiContext, hdc: u32, units: &[u16]) -> i32 {
    if units.is_empty() {
        return 0;
    }
    LineFont::of(ctx, hdc).width(ctx, units)
}

/// `draw_text_line_width` in a font by its handle, on no DC: None when
/// the handle names no TrueType font (a bitmap face's line is TextOut's).
pub fn font_draw_text_width(ctx: &ApiContext, handle: u32, units: &[u16]) -> Option<i32> {
    let font = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle)?;
    Some(draw_text_width_in(ctx, handle, &font, units))
}

/// `font_draw_text_width` in the TrueType font `font` that `handle` names
/// (a control that keeps its font realised).
pub fn draw_text_width_in(ctx: &ApiContext, handle: u32, font: &crate::win32::ttfont::Font, units: &[u16]) -> i32 {
    if units.is_empty() {
        return 0;
    }
    let attrs = DcAttrs { font: handle, ..DcAttrs::default() };
    LineFont::TrueType(font.clone(), attrs).width(ctx, units)
}

/// One line drawn as DrawTextW(DT_SINGLELINE | DT_NOPREFIX) draws it in
/// the font selected into `hdc`, its top left at (x, y), in a colour
/// (COLORREF) on a transparent background, cut at `clip` when one is
/// given: a control's label that Windows draws with DrawText where
/// `ttfont::draw_text_in` is TextOut's (#866). In a TrueType font the
/// line is Uniscribe's (kerned, with ligatures); in a bitmap face the
/// two are the same.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], color: u32, clip: Option<Rect>) {
    let saved = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return };
        let saved = (dc.attrs.text_color, dc.attrs.bk_mode, mirror::draw_text_shift(&dc.attrs));
        dc.attrs.text_color = color;
        dc.attrs.bk_mode = 1;
        saved
    };
    if !draw_text_line_as_set(ctx, memory, hdc, x + saved.2, y, units, clip) {
        crate::win32::ttfont::draw_text_in(ctx, memory, hdc, x, y, units, color, clip);
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_color = saved.0;
        dc.attrs.bk_mode = saved.1;
    }
}

/// `draw_text_line` in the DC's own text colour and background mode
/// (TabbedTextOutW's pieces). False when the line is not a shaped one (a
/// bitmap face, SetTextCharacterExtra's spacing): nothing is drawn then,
/// it is TextOut's. On a mirrored DC the line is where TextOut has it,
/// one left of DrawText's (Windows, MIRROR guest: "TabbedTextOut as
/// TextOut").
pub fn draw_text_line_as_set(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, units: &[u16], clip: Option<Rect>) -> bool {
    let font = LineFont::of(ctx, hdc);
    let (Some(shaped), LineFont::TrueType(_, attrs)) = (font.line(ctx, units, None, false), &font) else { return false };
    // From the cell's top left, the current position left alone.
    let mut attrs = attrs.clone();
    attrs.text_align = 0;
    let run = crate::win32::ttfont::layout_shaped(&shaped, &attrs, x, y);
    let options = if clip.is_some() { crate::win32::ttfont::ETO_CLIPPED } else { 0 };
    crate::win32::ttfont::draw_run(ctx, memory, hdc, options, clip, &run);
    true
}

// ── API surface ────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AbortDoc"
        | "CloseMetaFile"
        | "CreateCompatibleDC"
        | "CreateFontIndirectA"
        | "CreateHalftonePalette"
        | "CreateMetaFileA"
        | "CreatePalette"
        | "CreatePatternBrush"
        | "CreateRectRgnIndirect"
        | "CreateSolidBrush"
        | "DeleteDC"
        | "DeleteObject"
        | "EndDoc"
        | "EndPage"
        | "GetArcDirection"
        | "GetBkColor"
        | "GetBkMode"
        | "GetMapMode"
        | "GetObjectType"
        | "GetPolyFillMode"
        | "GetROP2"
        | "GetStockObject"
        | "GetStretchBltMode"
        | "GetTextAlign"
        | "GetTextCharset"
        | "GetTextColor"
        | "RealizePalette"
        | "SaveDC"
        | "StartPage"
        | "UnrealizeObject"
        | "CreateBrushIndirect"
        | "CreatePenIndirect" => 1,
        "CreateHatchBrush"
        | "GetClipBox"
        | "GetClipRgn"
        | "GetCurrentPositionEx"
        | "GetDeviceCaps"
        | "GetNearestColor"
        | "GetNearestPaletteIndex"
        | "GetTextMetricsA"
        | "GetViewportExtEx"
        | "GetViewportOrgEx"
        | "GetWindowExtEx"
        | "GetWindowOrgEx"
        | "RectVisible"
        | "ResizePalette"
        | "RestoreDC"
        | "SelectClipRgn"
        | "SelectObject"
        | "SetAbortProc"
        | "SetArcDirection"
        | "SetBkColor"
        | "SetBkMode"
        | "SetColorAdjustment"
        | "SetMapMode"
        | "SetMapperFlags"
        | "SetPolyFillMode"
        | "SetROP2"
        | "SetStretchBltMode"
        | "SetTextAlign"
        | "SetTextCharacterExtra"
        | "SetTextColor"
        | "StartDocA"
        | "GetDCOrgEx"
        | "GetRgnBox"
        | "GetCurrentObject"
        | "CreateDIBPatternBrushPt"
        | "SetDCBrushColor"
        | "SetDCPenColor"
        | "PaintRgn"
        | "InvertRgn"
        | "GetMiterLimit" => 2,
        "GetDCBrushColor" | "GetDCPenColor" => 1,
        "SetMiterLimit" => 3,
        "PolyPolyline" => 4,
        "CreateCompatibleBitmap"
        | "CreatePen"
        | "CreatePolygonRgn"
        | "DPtoLP"
        | "ExtSelectClipRgn"
        | "FillRgn"
        | "GetObjectA"
        | "GetPixel"
        | "GetTextFaceA"
        | "LPtoDP"
        | "LineTo"
        | "OffsetClipRgn"
        | "OffsetRgn"
        | "PolyBezier"
        | "PolyBezierTo"
        | "Polygon"
        | "Polyline"
        | "PolylineTo"
        | "PtVisible"
        | "SelectPalette"
        | "SetTextJustification"
        | "PtInRegion" => 3,
        "RectInRegion" | "SetLayout" => 2,
        "GetLayout" => 1,
        "GdiEntry13" => 0,
        "CombineRgn"
        | "CreateDCA"
        | "CreateICA"
        | "CreateRectRgn"
        | "EnumFontFamiliesA"
        | "EnumMetaFile"
        | "GetCharWidthA"
        | "GetDIBColorTable"
        | "GetPaletteEntries"
        | "GetTextExtentPointA"
        | "GetTextExtentPoint32A"
        | "MoveToEx"
        | "OffsetViewportOrgEx"
        | "OffsetWindowOrgEx"
        | "PlayMetaFileRecord"
        | "PolyDraw"
        | "SetBrushOrgEx"
        | "SetDIBColorTable"
        | "SetPaletteEntries"
        | "SetPixel"
        | "SetPixelV"
        | "SetViewportExtEx"
        | "SetViewportOrgEx"
        | "SetWindowExtEx"
        | "SetWindowOrgEx"
        | "CreateEllipticRgn"
        | "PolyPolygon" => 4,
        "CreateBitmap"
        | "Ellipse"
        | "EnumFontFamiliesExA"
        | "Escape"
        | "ExcludeClipRect"
        | "ExtCreatePen"
        | "ExtFloodFill"
        | "IntersectClipRect"
        | "Rectangle"
        | "SetRectRgn"
        | "TextOutA"
        | "FloodFill" => {
            if name == "FloodFill" {
                4
            } else {
                5
            }
        }
        "CreateDIBSection" | "CreateDIBitmap" | "PatBlt" | "AngleArc" | "ScaleViewportExtEx"
        | "ScaleWindowExtEx" => 6,
        "GetDIBits" | "RoundRect" | "SetDIBits" => 7,
        "ExtTextOutA" | "ExtTextOutW" => 8,
        "ArcTo" | "BitBlt" | "Arc" | "Pie" | "Chord" => 9,
        "StretchBlt" | "GdiTransparentBlt" | "GdiAlphaBlend" => 11,
        "GdiGradientFill" => 6,
        "GetRegionData" | "ExtCreateRegion" | "GetBitmapBits" | "SetBitmapBits" => 3,
        "PlgBlt" => 10,
        "CreateRoundRectRgn" => 6,
        "FrameRgn" => 5,
        "CreateEllipticRgnIndirect" => 1,
        "SetDIBitsToDevice" | "MaskBlt" => 12,
        "StretchDIBits" => 13,
        "CreateFontA" => 14,
        _ => return None,
    })
}

/// A packed DIB (a BITMAPINFO and its bits after it, as
/// CreateDIBPatternBrushPt takes it) as a surface.
fn packed_dib_surface(memory: &mut dyn GuestMemory, va: u32, usage: u32) -> Option<Surface> {
    let info = read_dib_info(memory, va, usage, &default_palette())?;
    let table = if info.bpp <= 8 { info.color_count as u32 * if usage == 1 { 2 } else { 4 } } else { 0 };
    let bits = memory.read_bytes(info.table_va + table, info.image_size()).unwrap_or_default();
    let mut surface = Surface::new(info.width.abs(), info.height.abs(), 24);
    decode_dib(&info, &bits, &mut surface, 0, info.height.unsigned_abs() as usize);
    Some(surface)
}

/// CreatePen and CreatePenIndirect. PS_NULL is the stock NULL_PEN; a
/// style past PS_INSIDEFRAME is a solid pen (Wine's pen.c,
/// test_logpen, from Windows); the width is its size.
fn create_pen(ctx: &ApiContext, style: u32, width: i32, color: u32) -> u32 {
    let kind = style & gdipen::PS_STYLE_MASK;
    if kind == gdipen::PS_NULL {
        return NULL_PEN;
    }
    let kind = if kind > gdipen::PS_INSIDEFRAME { gdipen::PS_SOLID } else { kind };
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Pen(Pen::plain(kind, width.saturating_abs(), color)))
}

/// ExtCreatePen(style, width, &LOGBRUSH, count, entries) (#304): the
/// whole style kept, with the brush and the user style, and the checks
/// Windows makes (Wine's pen.c: test_logpen, test_brush_pens,
/// test_ps_userstyle; its win32u NtGdiExtCreatePen).
fn ext_create_pen(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    use gdipen::*;
    let (style, width, lb, count, entries_va) = (args[0], args[1], args[2], args[3], args[4]);
    let invalid = || {
        ctx.shared.borrow_mut().last_error = 87;
        0
    };
    let brush_style = memory.read_u32(lb).unwrap_or(0);
    let color = memory.read_u32(lb + 4).unwrap_or(0);
    // lbHatch is pointer-sized; OTW's addresses fit its low half.
    let hatch = memory.read_u32(lb + 8).unwrap_or(0);
    let geometric = style & PS_TYPE_MASK == PS_GEOMETRIC;
    let kind = style & PS_STYLE_MASK;
    if (count != 0 || entries_va != 0) && kind != PS_USERSTYLE {
        return invalid();
    }
    let mut entries = Vec::new();
    match kind {
        PS_NULL => return NULL_PEN,
        0..=4 => {}
        PS_USERSTYLE => {
            // A count of none (or a negative one) fails without an error.
            if count as i32 <= 0 {
                return 0;
            }
            if count > 16 || entries_va == 0 {
                return invalid();
            }
            entries = (0..count).map(|i| memory.read_u32(entries_va + 4 * i).unwrap_or(0)).collect();
            if geometric && (entries.iter().all(|&e| e == 0) || entries.iter().any(|&e| (e as i32) < 0)) {
                return invalid();
            }
        }
        // Geometric pens only.
        PS_INSIDEFRAME if geometric => {}
        // Cosmetic pens only.
        PS_ALTERNATE if !geometric => {}
        _ => return invalid(),
    }
    if geometric {
        if brush_style == 1 {
            return NULL_PEN;
        }
    } else if width != 1 || brush_style != 0 {
        return invalid();
    }
    let (brush_style, color, brush) = match brush_style {
        0 => (0, color, Brush::Solid(color)),
        // A hatch past HS_DIAGCROSS (up to HS_API_MAX) is solid.
        2 if hatch <= 5 => (2, color, Brush::Hatch(hatch, color)),
        2 if hatch < 12 => (0, color, Brush::Solid(color)),
        // BS_PATTERN, BS_PATTERN8X8: the bitmap's copy.
        3 | 7 => match ctx.shared.borrow().gdi.bitmap_surface(hatch) {
            Some(surface) => (3, 0, Brush::Pattern(surface.clone())),
            None => return invalid(),
        },
        // BS_DIBPATTERN (a global handle: in OTW its address), and
        // BS_DIBPATTERNPT: a packed DIB; GetObject says BS_DIBPATTERNPT.
        5 | 6 => match packed_dib_surface(memory, hatch, color) {
            Some(surface) => (6, 0, Brush::Pattern(surface)),
            None => return invalid(),
        },
        _ => return invalid(),
    };
    let pen = Pen { style, width: (width as i32).saturating_abs(), color, ext: Some(Box::new(ExtPen { brush_style, hatch, brush, entries })) };
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Pen(pen))
}

/// GetObject of a pen (Wine's win32u PEN_GetObject; pen.c's
/// test_logpen): a LOGPEN (16 bytes), or an extended pen's EXTLOGPEN
/// (with its pointer-sized elpHatch) and style entries. Too small a
/// buffer gets nothing.
fn pen_object_bytes(pen: &Pen, size: usize, x64: bool) -> Option<Vec<u8>> {
    let words = |v: &[u32]| v.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    // EXTLOGPEN's size (with its one style entry), and where the entries
    // start.
    let (extlogpen, entries_at) = if x64 { (32, 28) } else { (28, 24) };
    let Some(ext) = &pen.ext else {
        if size < 16 {
            return None;
        }
        // An EXTLOGPEN's size for the null pen gets one (width 0).
        if pen.style & 0xF == gdipen::PS_NULL && size == extlogpen {
            let mut b = words(&[pen.style, 0, 0, pen.color]);
            if x64 {
                b.extend([0; 4]);
                b.extend(0u64.to_le_bytes());
            } else {
                b.extend(0u32.to_le_bytes());
            }
            b.extend(words(&[0]));
            b.resize(extlogpen, 0);
            return Some(b);
        }
        return Some(words(&[pen.style, pen.width as u32, 0, pen.color]));
    };
    let mut b = words(&[pen.style, pen.width as u32, ext.brush_style, pen.color]);
    if x64 {
        b.extend((ext.hatch as u64).to_le_bytes());
    } else {
        b.extend(ext.hatch.to_le_bytes());
    }
    b.extend(words(&[ext.entries.len() as u32]));
    debug_assert_eq!(b.len(), entries_at);
    b.extend(words(&ext.entries));
    (size >= b.len()).then_some(b)
}

/// SetMiterLimit's limit (its bits) and the pointer for the old one: on
/// the stack in a 32-bit program, else the float is in a vector
/// register (XMM1 on x64, as the second parameter; S0 on ARM64, the
/// first float) and the pointer in the next integer one.
pub fn miter_args(memory: &mut dyn GuestMemory, args: &[u32]) -> (u32, u32) {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    if memory.ptr_size() != 8 {
        (arg(1), arg(2))
    } else if memory.is_arm64() {
        (memory.xmm(0) as u32, arg(1))
    } else {
        (memory.xmm(1) as u32, arg(2))
    }
}

/// `GetObjectType` values.
fn object_type(shared: &SharedState, handle: u32) -> u32 {
    // OBJ_ENHMETADC.
    if shared.gdi.emf.contains_key(&handle) {
        return 12;
    }
    // OBJ_METADC.
    if shared.gdi.wmf.contains_key(&handle) {
        return 4;
    }
    if let Some(dc) = shared.gdi.dcs.get(&handle) {
        return if matches!(dc.target, DcTarget::Memory) {
            10
        } else {
            3
        };
    }
    match shared.gdi.objects.get(&handle) {
        // OBJ_EXTPEN.
        Some(GdiObject::Pen(Pen { ext: Some(_), .. })) => 11,
        Some(GdiObject::Pen(_)) => 1,
        Some(GdiObject::Brush(_)) => 2,
        Some(GdiObject::Palette(_)) => 5,
        Some(GdiObject::Font(_)) => 6,
        Some(GdiObject::Bitmap(_)) => 7,
        Some(GdiObject::Region(_)) => 8,
        Some(GdiObject::MetaFile(_)) => 9,
        Some(GdiObject::EnhMetaFile(_)) => 13,
        None => 0,
    }
}

/// NULLREGION (1), SIMPLEREGION (2) or COMPLEXREGION (3), by the
/// region's rectangles in Windows' form: two halves of a rectangle are
/// a simple region.
pub fn region_kind(region: &Region) -> u32 {
    match region.banded().len() {
        0 => 1,
        1 => 2,
        _ => 3,
    }
}

fn read_logfont(memory: &mut dyn GuestMemory, va: u32) -> Option<LogFont> {
    let bytes = memory.read_bytes(va, 60)?;
    let v = |i: usize| i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let face_bytes = &bytes[28..60];
    let end = face_bytes.iter().position(|b| *b == 0).unwrap_or(32);
    Some(LogFont {
        height: v(0),
        width: v(4),
        escapement: v(8),
        weight: v(16),
        italic: bytes[20] != 0,
        underline: bytes[21] != 0,
        strike: bytes[22] != 0,
        charset: bytes[23],
        pitch: bytes[27],
        quality: bytes[26],
        face: face_bytes[..end].to_vec(),
    })
}

fn logfont_bytes(font: &LogFont) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(60);
    for value in [
        font.height,
        font.width,
        font.escapement,
        font.escapement,
        font.weight,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[
        font.italic as u8,
        font.underline as u8,
        font.strike as u8,
        font.charset,
        0,
        0,
        font.quality,
        font.pitch,
    ]);
    let mut face = font.face.clone();
    face.truncate(31);
    face.resize(32, 0);
    bytes.extend_from_slice(&face);
    bytes
}

fn textmetric_bytes(font: &LogFont) -> Vec<u8> {
    let face = font.face();
    let descent = face.height - face.ascent;
    let internal = (face.height - (font.cell_height() as f32 / 1.2) as i32).max(0);
    let mut bytes = Vec::with_capacity(56);
    for value in [
        face.height,
        face.ascent,
        descent,
        internal,
        0,
        face.average_width(),
        face.max_width(),
        if face.bold { 700 } else { 400 },
        0,
        96,
        96,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0x20, 0xFF, 0x1F, 0x20]);
    bytes.extend_from_slice(&[
        font.italic as u8,
        font.underline as u8,
        font.strike as u8,
        0x22,
        font.charset,
    ]);
    bytes.resize(56, 0);
    bytes
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &ImportName,
    args: &[u32],
) -> Option<ApiOutcome> {
    let name = name_of(name)?;
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let a = |i: usize| args[i] as i32;

    match name {
        // ── DC lifetime ──
        "CreateCompatibleDC" => {
            let handle = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Memory);
            ok(handle)
        }
        "CreateDCA" | "CreateICA" => {
            let driver = read_cstr(memory, args[0]).to_ascii_uppercase();
            let device = read_cstr(memory, args[1]).to_ascii_uppercase();
            // The display by driver name, or a monitor by device name
            // (\\.\DISPLAY1, as GetMonitorInfo gives it).
            let target =
                if driver == b"DISPLAY" || args[0] == 0 && (device.is_empty() || device.starts_with(b"\\\\.\\DISPLAY")) {
                    DcTarget::Screen
                } else if printer::is_printer(&String::from_utf8_lossy(&device)) {
                    // The one printer (#644): a DC with no surface, for the
                    // page its DEVMODE asks for.
                    let devmode = args.get(3).copied().unwrap_or(0);
                    let page = if devmode != 0 {
                        let wide = printer::is_wide(memory, devmode);
                        printer::read_devmode(memory, devmode, wide, printer::Page::default())
                    } else {
                        printer::Page::default()
                    };
                    let mut shared = ctx.shared.borrow_mut();
                    let handle = shared.gdi.new_dc(DcTarget::Info);
                    shared.gdi.printers.insert(handle, page);
                    return ok(handle);
                } else {
                    // No other printers are installed.
                    return ok(0);
                };
            let handle = ctx.shared.borrow_mut().gdi.new_dc(target);
            ok(handle)
        }
        "DeleteDC" => {
            ctx.shared.borrow_mut().gdi.printers.remove(&args[0]);
            let removed = ctx.shared.borrow_mut().gdi.dcs.remove(&args[0]).is_some();
            ok(removed as u32)
        }
        "SaveDC" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdi.dcs.get_mut(&args[0]) {
                Some(dc) => {
                    dc.saved.push(dc.attrs.clone());
                    let depth = dc.saved.len() as u32;
                    drop(shared);
                    ok(depth)
                }
                None => ok(0),
            }
        }
        "RestoreDC" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdi.dcs.get_mut(&args[0]) {
                Some(dc) => {
                    let level = a(1);
                    let target_len = if level < 0 {
                        dc.saved.len() as i32 + level
                    } else {
                        level - 1
                    };
                    if target_len < 0 || target_len as usize >= dc.saved.len() {
                        return ok(0);
                    }
                    dc.saved.truncate(target_len as usize + 1);
                    if let Some(attrs) = dc.saved.pop() {
                        dc.attrs = attrs;
                    }
                    mirror::refresh(&mut shared, args[0]);
                    ok(1)
                }
                None => ok(0),
            }
        }

        // ── Objects ──
        "GetStockObject" => {
            let index = args[0];
            // 18 and 19: DC_BRUSH and DC_PEN.
            if index <= 19 && index != 9 {
                ok(STOCK_BASE + index * 4)
            } else {
                ok(0)
            }
        }
        "CreatePen" | "CreatePenIndirect" => {
            let (style, width, color) = if name == "CreatePen" {
                (args[0], a(1), args[2])
            } else {
                (memory.read_u32(args[0]).unwrap_or(0), memory.read_u32(args[0] + 4).unwrap_or(1) as i32, memory.read_u32(args[0] + 12).unwrap_or(0))
            };
            ok(create_pen(ctx, style, width, color))
        }
        "ExtCreatePen" => ok(ext_create_pen(ctx, memory, args)),
        "CreateSolidBrush" => {
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Brush(Brush::Solid(args[0])));
            ok(handle)
        }
        "CreateHatchBrush" => {
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Brush(Brush::Hatch(args[0], args[1])));
            ok(handle)
        }
        "CreateBrushIndirect" => {
            let style = memory.read_u32(args[0]).unwrap_or(0);
            let color = memory.read_u32(args[0] + 4).unwrap_or(0);
            let hatch = memory.read_u32(args[0] + 8).unwrap_or(0);
            let mut shared = ctx.shared.borrow_mut();
            let brush = match style {
                0 => Brush::Solid(color),
                1 => Brush::Null,
                2 => Brush::Hatch(hatch, color),
                3 => match shared.gdi.bitmap_surface(hatch) {
                    Some(surface) => Brush::Pattern(surface.clone()),
                    None => Brush::Null,
                },
                _ => Brush::Solid(color),
            };
            let handle = shared.gdi.insert(GdiObject::Brush(brush));
            ok(handle)
        }
        "CreatePatternBrush" => {
            let mut shared = ctx.shared.borrow_mut();
            let surface = shared.gdi.bitmap_surface(args[0]).cloned();
            match surface {
                Some(surface) => {
                    let handle = shared.gdi.insert(GdiObject::Brush(Brush::Pattern(surface)));
                    ok(handle)
                }
                None => ok(0),
            }
        }
        "CreateDIBPatternBrushPt" => {
            let Some(surface) = packed_dib_surface(memory, args[0], args[1]) else {
                return ok(0);
            };
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Brush(Brush::Pattern(surface)));
            ok(handle)
        }
        "CreateFontIndirectA" => match read_logfont(memory, args[0]) {
            Some(font) => {
                let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(font));
                ok(handle)
            }
            None => ok(0),
        },
        "CreateFontA" => {
            let face = read_cstr(memory, args[13]);
            let font = LogFont {
                height: a(0),
                width: a(1),
                escapement: a(2),
                weight: a(4),
                italic: args[5] != 0,
                underline: args[6] != 0,
                strike: args[7] != 0,
                charset: args[8] as u8,
                pitch: args[12] as u8,
                quality: args[11] as u8,
                face,
            };
            let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(font));
            ok(handle)
        }
        "CreateBitmap" => {
            let (width, height, bpp) = (a(0).max(0), a(1).max(0), args[3] as u16);
            let mono = bpp <= 1 && args[2] <= 1;
            // A 32-bit bitmap keeps each pixel's alpha byte, as on
            // Windows (#265); the other colour depths are 24-bit surfaces.
            // A size too large to make: NULL, ERROR_NOT_ENOUGH_MEMORY, as
            // Windows (no block of gigabytes asked of OTW's heap, #348).
            let made = match bpp {
                _ if mono => Surface::try_new(width, height, 1),
                32 => Surface::try_with_alpha(width, height),
                _ => Surface::try_new(width, height, 24),
            };
            let Some(mut surface) = made else {
                ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                return ok(0);
            };
            if args[4] != 0 {
                let bits_per_pixel = if mono { 1 } else { bpp.max(1) };
                let stride = ((width as usize * bits_per_pixel as usize + 15) / 16) * 2;
                if let Some(bytes) = memory.read_bytes(args[4], stride * height as usize) {
                    for y in 0..height as usize {
                        for x in 0..width as usize {
                            let row = &bytes[y * stride..];
                            let color = match bits_per_pixel {
                                1 => {
                                    if row[x / 8] & (0x80 >> (x % 8)) != 0 {
                                        0xFFFFFF
                                    } else {
                                        0
                                    }
                                }
                                8 => {
                                    let palette = halftone_palette();
                                    palette[row[x] as usize]
                                }
                                16 => {
                                    let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) as u32;
                                    expand(v, 0x7C00) << 16
                                        | expand(v, 0x03E0) << 8
                                        | expand(v, 0x1F)
                                }
                                24 => {
                                    (row[x * 3 + 2] as u32) << 16
                                        | (row[x * 3 + 1] as u32) << 8
                                        | row[x * 3] as u32
                                }
                                32 => u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]),
                                _ => 0,
                            };
                            surface.put(x as i32, y as i32, color);
                        }
                    }
                }
            }
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            ok(handle)
        }
        "CreateCompatibleBitmap" => {
            let mut shared = ctx.shared.borrow_mut();
            // The display's format: 32 bits a pixel whose alpha byte GDI
            // keeps, as on Windows (#268); monochrome for a DC with a
            // monochrome bitmap in it.
            let bpp = if shared.gdi.dc_bpp(args[0]) == 1 { 1 } else { 32 };
            // Too large to make: NULL, ERROR_NOT_ENOUGH_MEMORY (#348).
            let made = if bpp == 1 {
                Surface::try_new(a(1).max(0), a(2).max(0), 1)
            } else {
                Surface::try_with_alpha(a(1).max(0), a(2).max(0))
            };
            let Some(mut surface) = made else {
                drop(shared);
                ctx.shared.borrow_mut().last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                return ok(0);
            };
            if bpp != 1 {
                surface.pixels.fill(0);
            }
            let handle = shared
                .gdi
                .insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            ok(handle)
        }
        "CreateDIBitmap" => {
            let palette = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.palette_of(&attrs)
            };
            let Some(header) = read_dib_info(memory, args[1], 0, &palette) else {
                return ok(0);
            };
            // As CreateCompatibleBitmap: the display's 32 bits with alpha
            // (#268), or monochrome.
            let (width, height) = (header.width.abs(), header.height.abs());
            let mut surface = if args[0] != 0 && ctx.shared.borrow().gdi.dc_bpp(args[0]) == 1 {
                Surface::new(width, height, 1)
            } else {
                Surface::with_alpha(width, height)
            };
            if args[2] & 4 != 0 && args[3] != 0 {
                if let Some(info) = read_dib_info(memory, args[4], args[5], &palette) {
                    let size = if info.compression == 1 || info.compression == 2 {
                        info.size_image as usize
                    } else {
                        info.image_size()
                    };
                    let bits = memory.read_bytes(args[3], size).unwrap_or_default();
                    decode_dib(
                        &info,
                        &bits,
                        &mut surface,
                        0,
                        info.height.unsigned_abs() as usize,
                    );
                }
            }
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            ok(handle)
        }
        "CreateDIBSection" => {
            let palette = default_palette();
            let Some(mut info) = read_dib_info(memory, args[1], args[2], &palette) else {
                return ok(0);
            };
            // BI_BITFIELDS: no DIB_PAL_COLORS, no mask of 0 (any other
            // mask goes); a 16-bit BI_RGB section is a 5-5-5 BI_BITFIELDS
            // one, as GetObject shows (Wine's tests, #269).
            match info.masks {
                Some(_) if args[2] != 0 => return ok(0),
                Some((r, g, b)) if r == 0 || g == 0 || b == 0 => return ok(0),
                None if info.bpp == 16 => info.masks = Some(MASKS_555),
                _ => {}
            }
            let size = info.image_size() as u32;
            // (A 64-bit process's heap grows when full, as for HeapAlloc:
            // VLC's Qt calls qFatal when this fails.)
            let bits = crate::win32::vmem::heap_alloc(ctx, memory, size.max(4)).unwrap_or(0);
            if bits == 0 {
                return ok(0);
            }
            let _ = memory.write_bytes(bits, &vec![0u8; size as usize]);
            if args[3] != 0 {
                let _ = memory.write_ptr(args[3], bits as u64);
            }
            let colors = if info.bpp <= 8 {
                info.colors.clone()
            } else {
                Vec::new()
            };
            let mut surface = Surface::new(
                info.width.abs(),
                info.height.abs(),
                if info.bpp == 1 && colors.first() == Some(&0) && colors.get(1) == Some(&0xFFFFFF) {
                    1
                } else {
                    24
                },
            );
            let zero = colors.first().copied().unwrap_or(0);
            surface.pixels.fill(zero);
            let section = DibSection {
                bits,
                bpp: info.bpp,
                width: info.width,
                height: info.height,
                colors,
                masks: info.masks,
            };
            // A 32-bit section's pixels keep their alpha byte through
            // drawing, as on Windows (#264).
            surface.alpha = has_alpha_byte(&section);
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Bitmap(Bitmap {
                    surface,
                    dib: Some(section),
                }));
            ok(handle)
        }
        "CreateRectRgn" => {
            let region = Region::from_rect(Rect::new(a(0), a(1), a(2), a(3)).normalized());
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Region(region));
            ok(handle)
        }
        "CreateRectRgnIndirect" => {
            let rect = read_rect(memory, args[0]).unwrap_or_default().normalized();
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Region(Region::from_rect(rect)));
            ok(handle)
        }
        // Windows' elliptic and round-rect regions (see Region::round_rect):
        // an ellipse is a round rectangle with corners its whole size.
        "CreateEllipticRgn" | "CreateEllipticRgnIndirect" | "CreateRoundRectRgn" => {
            let rect = if name == "CreateEllipticRgnIndirect" {
                read_rect(memory, args[0]).unwrap_or_default()
            } else {
                Rect::new(a(0), a(1), a(2), a(3))
            };
            let (ew, eh) = if name == "CreateRoundRectRgn" { (a(4), a(5)) } else { (rect.right - rect.left, rect.bottom - rect.top) };
            let region = Region::round_rect(rect.left, rect.top, rect.right, rect.bottom, ew, eh);
            let handle = ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region));
            ok(handle)
        }
        "CreatePolygonRgn" => {
            let points = read_points(memory, args[0], args[1]);
            let spans = gfx::polygon_spans(&points, args[2] == 2);
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Region(Region::from_spans(&spans)));
            ok(handle)
        }
        "SetRectRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(GdiObject::Region(region)) = shared.gdi.objects.get_mut(&args[0]) {
                *region = Region::from_rect(Rect::new(a(1), a(2), a(3), a(4)).normalized());
                return ok(1);
            }
            ok(0)
        }
        "CombineRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let get = |handle: u32, shared: &SharedState| match shared.gdi.objects.get(&handle) {
                Some(GdiObject::Region(region)) => Some(region.clone()),
                _ => None,
            };
            let Some(src1) = get(args[1], &shared) else {
                return ok(0);
            };
            let src2 = get(args[2], &shared).unwrap_or_default();
            let result = match args[3] {
                1 => src1.intersect(&src2),
                2 => src1.union(&src2),
                3 => src1.xor(&src2),
                4 => src1.subtract(&src2),
                _ => src1,
            };
            let kind = region_kind(&result);
            if let Some(GdiObject::Region(region)) = shared.gdi.objects.get_mut(&args[0]) {
                *region = result;
                return ok(kind);
            }
            ok(0)
        }
        "OffsetRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(GdiObject::Region(region)) = shared.gdi.objects.get_mut(&args[0]) {
                region.offset(a(1), a(2));
                let kind = region_kind(region);
                return ok(kind);
            }
            ok(0)
        }
        "GetRgnBox" => {
            let region = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => region.clone(),
                _ => return ok(0),
            };
            let _ = write_rect(memory, args[1], region.bounds());
            ok(region_kind(&region))
        }
        // GetRegionData(region, size, RGNDATA*): the RGNDATAHEADER (dwSize
        // 32, iType RDH_RECTANGLES, nCount, nRgnSize, rcBound) and the
        // rectangles after it, y-x banded (Region::banded). With no buffer
        // the size it needs; with one too small 0; else `size`.
        "GetRegionData" => {
            let Some(rects) = (match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => Some(region.banded()),
                _ => None,
            }) else {
                return ok(0);
            };
            let needed = 32 + 16 * rects.len() as u32;
            if args[2] == 0 {
                return ok(needed);
            }
            if args[1] < needed {
                return ok(0);
            }
            let bound = rects.iter().fold(Rect::default(), |acc, r| acc.union(r));
            let mut data = Vec::with_capacity(needed as usize);
            for value in [32, 1, rects.len() as u32, 16 * rects.len() as u32] {
                data.extend_from_slice(&value.to_le_bytes());
            }
            for rect in std::iter::once(&bound).chain(&rects) {
                for value in [rect.left, rect.top, rect.right, rect.bottom] {
                    data.extend_from_slice(&value.to_le_bytes());
                }
            }
            ok(if memory.write_bytes(args[2], &data).is_some() { args[1] } else { 0 })
        }
        // ExtCreateRegion(XFORM*, size, RGNDATA*): a region of the
        // rectangles (nCount of them after the 32-byte header), each moved
        // through the XFORM when one is given.
        "ExtCreateRegion" => match ext_create_region(memory, args[0], args[1], args[2]) {
            Some(region) => ok(ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region))),
            None => ok(0),
        },
        // Mirrored DCs (#805, `mirror`): the old layout, GDI_ERROR for no
        // DC.
        "SetLayout" => ok(mirror::set_layout(&mut ctx.shared.borrow_mut(), args[0], args[1])),
        "GetLayout" => ok(mirror::get_layout(&ctx.shared.borrow(), args[0])),
        // GdiEntry13, DdQueryDisplaySettingsUniqueness: a count that
        // changes with the display mode. WPF's composition engine looks
        // it up by name and calls it without checking (#58).
        "GdiEntry13" => ok(1),
        // RectInRegion(region, RECT*): whether any of the rectangle is in
        // the region (WPF's dirty regions).
        "RectInRegion" => {
            let rect = read_rect(memory, args[1]).unwrap_or_default();
            let inside = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => region.intersects_rect(&rect),
                _ => false,
            };
            ok(inside as u32)
        }
        "PtInRegion" => {
            let inside = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Region(region)) => region.contains(a(1), a(2)),
                _ => false,
            };
            ok(inside as u32)
        }
        "CreatePalette" => {
            let count = read_u16(memory, args[0] + 2) as usize;
            let bytes = memory
                .read_bytes(args[0] + 4, count * 4)
                .unwrap_or_default();
            let entries = bytes
                .chunks_exact(4)
                .map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)
                .collect();
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Palette(entries));
            ok(handle)
        }
        "CreateHalftonePalette" => {
            let handle = ctx
                .shared
                .borrow_mut()
                .gdi
                .insert(GdiObject::Palette(halftone_palette()));
            ok(handle)
        }
        "GetPaletteEntries" => {
            let entries = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Palette(entries)) => entries.clone(),
                _ => return ok(0),
            };
            if args[3] == 0 {
                return ok(entries.len() as u32);
            }
            let start = args[1] as usize;
            let end = (start + args[2] as usize).min(entries.len());
            let mut bytes = Vec::new();
            for entry in entries.iter().take(end).skip(start) {
                bytes.extend_from_slice(&[
                    (entry >> 16) as u8,
                    (entry >> 8) as u8,
                    *entry as u8,
                    0,
                ]);
            }
            let _ = memory.write_bytes(args[3], &bytes);
            ok(end.saturating_sub(start) as u32)
        }
        "SetPaletteEntries" => {
            let bytes = memory
                .read_bytes(args[3], args[2] as usize * 4)
                .unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            if let Some(GdiObject::Palette(entries)) = shared.gdi.objects.get_mut(&args[0]) {
                for (index, chunk) in bytes.chunks_exact(4).enumerate() {
                    let slot = args[1] as usize + index;
                    if slot < entries.len() {
                        entries[slot] =
                            (chunk[0] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[2] as u32;
                    }
                }
                return ok(args[2]);
            }
            ok(0)
        }
        "ResizePalette" => {
            let mut shared = ctx.shared.borrow_mut();
            // (A LOGPALETTE has a WORD of entries: no more, #350.)
            if args[1] > 0xFFFF {
                return ok(0);
            }
            if let Some(GdiObject::Palette(entries)) = shared.gdi.objects.get_mut(&args[0]) {
                entries.resize(args[1] as usize, 0);
                return ok(1);
            }
            ok(0)
        }
        "GetNearestPaletteIndex" => {
            let entries = match ctx.shared.borrow().gdi.objects.get(&args[0]) {
                Some(GdiObject::Palette(entries)) => entries.clone(),
                _ => return ok(u32::MAX),
            };
            if entries.is_empty() {
                return ok(u32::MAX);
            }
            ok(nearest_index(&entries, colorref_to_rgb(args[1] & 0xFF_FFFF)) as u32)
        }
        "GetNearestColor" => {
            let shared = ctx.shared.borrow();
            let attrs = shared
                .gdi
                .dcs
                .get(&args[0])
                .map(|dc| dc.attrs.clone())
                .unwrap_or_default();
            let rgb = shared.gdi.color(&attrs, args[1]);
            let rgb = if shared.gdi.dc_bpp(args[0]) == 1 {
                if rgb == 0xFFFFFF {
                    rgb
                } else {
                    0
                }
            } else {
                rgb
            };
            ok(rgb_to_colorref(rgb))
        }
        "SelectPalette" => {
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdi.dcs.get_mut(&args[0]) {
                Some(dc) => {
                    let previous = dc.attrs.palette;
                    dc.attrs.palette = args[1];
                    ok(previous)
                }
                None => ok(0),
            }
        }
        "RealizePalette" => ok(0),
        "UnrealizeObject" => ok(1),
        "DeleteObject" => {
            let handle = args[0];
            if GdiState::is_stock(handle) {
                return ok(1);
            }
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            let Some(object) = shared.gdi.objects.remove(&handle) else { return ok(0) };
            // A DIB section's bits go back to the heap, unless a DC still
            // has it selected (its program may draw there yet). They were
            // never given back: each backing store Qt made and deleted as
            // VLC looped a clip stayed, until CreateDIBSection failed.
            if let GdiObject::Bitmap(Bitmap { dib: Some(section), .. }) = &object {
                if !shared.gdi.dcs.values().any(|dc| dc.attrs.bitmap == handle) {
                    shared.heap.free(section.bits);
                }
            }
            ok(1)
        }
        "SelectObject" => {
            let (hdc, handle) = (args[0], args[1]);
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            let kind = match shared.gdi.objects.get(&handle) {
                Some(GdiObject::Pen(_)) => 1,
                Some(GdiObject::Brush(_)) => 2,
                Some(GdiObject::Font(_)) => 6,
                Some(GdiObject::Bitmap(_)) => 7,
                Some(GdiObject::Region(region)) => {
                    let region = region.clone();
                    mirror::refresh(shared, hdc);
                    if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
                        let region = dc.attrs.mirror_region(&region);
                        let kind = region_kind(&region);
                        dc.attrs.clip = Some(region);
                        return ok(kind);
                    }
                    return ok(0);
                }
                _ => return ok(0),
            };
            let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else {
                return ok(0);
            };
            let previous = match kind {
                1 => std::mem::replace(&mut dc.attrs.pen, handle),
                2 => std::mem::replace(&mut dc.attrs.brush, handle),
                6 => std::mem::replace(&mut dc.attrs.font, handle),
                _ => {
                    if !matches!(dc.target, DcTarget::Memory) {
                        return ok(0);
                    }
                    let previous = std::mem::replace(&mut dc.attrs.bitmap, handle);
                    dc.attrs.clip = None;
                    previous
                }
            };
            if kind == 7 {
                // (A mirrored DC mirrors in its new bitmap's width.)
                mirror::refresh(shared, hdc);
            }
            ok(previous)
        }
        "GetCurrentObject" => {
            let shared = ctx.shared.borrow();
            let Some(dc) = shared.gdi.dcs.get(&args[0]) else {
                return ok(0);
            };
            ok(match args[1] {
                1 => dc.attrs.pen,
                2 => dc.attrs.brush,
                5 => dc.attrs.palette,
                6 => dc.attrs.font,
                7 => dc.attrs.bitmap,
                _ => 0,
            })
        }
        "GetObjectType" => {
            let kind = object_type(&ctx.shared.borrow(), args[0]);
            ok(kind)
        }
        "GetObjectA" => {
            let (handle, size, out) = (args[0], args[1] as usize, args[2]);
            let object = ctx.shared.borrow().gdi.objects.get(&handle).cloned();
            let bytes: Vec<u8> = match object {
                Some(GdiObject::Pen(pen)) => {
                    let x64 = memory.ptr_size() == 8;
                    if out == 0 {
                        // The size: what a big enough buffer gets.
                        return ok(pen_object_bytes(&pen, usize::MAX, x64).map_or(0, |b| b.len()) as u32);
                    }
                    let Some(bytes) = pen_object_bytes(&pen, size, x64) else { return ok(0) };
                    let _ = memory.write_bytes(out, &bytes);
                    return ok(bytes.len() as u32);
                }
                Some(GdiObject::Brush(brush)) => {
                    let (style, color, hatch) = match brush {
                        Brush::Null => (1, 0, 0),
                        Brush::Solid(color) => (0, color, 0),
                        Brush::Hatch(style, color) => (2, color, style),
                        Brush::Pattern(_) => (3, 0, 0),
                    };
                    let mut b = Vec::new();
                    for v in [style, color, hatch] {
                        b.extend_from_slice(&v.to_le_bytes());
                    }
                    b
                }
                Some(GdiObject::Font(font)) => logfont_bytes(&font),
                Some(GdiObject::Bitmap(bitmap)) => {
                    let surface = &bitmap.surface;
                    let bpp = match &bitmap.dib {
                        Some(section) => section.bpp,
                        None => ddb_bpp(surface),
                    };
                    let width_bytes = match &bitmap.dib {
                        Some(_) => ((surface.width as u32 * bpp as u32 + 31) / 32) * 4,
                        None => ((surface.width as u32 * bpp as u32 + 15) / 16) * 2,
                    };
                    let mut b = Vec::new();
                    for v in [
                        0u32,
                        surface.width as u32,
                        surface.height as u32,
                        width_bytes,
                    ] {
                        b.extend_from_slice(&v.to_le_bytes());
                    }
                    b.extend_from_slice(&1u16.to_le_bytes());
                    b.extend_from_slice(&bpp.to_le_bytes());
                    let bits = bitmap.dib.as_ref().map_or(0, |d| d.bits);
                    // In a 64-bit process bmBits is 8 bytes, aligned: at
                    // offset 24 (BITMAP is 32); DIBSECTION's dshSection is
                    // too (104 in all).
                    let x64 = memory.ptr_size() == 8;
                    if x64 {
                        b.extend_from_slice(&[0; 4]);
                        b.extend_from_slice(&(bits as u64).to_le_bytes());
                    } else {
                        b.extend_from_slice(&bits.to_le_bytes());
                    }
                    if let Some(section) = &bitmap.dib {
                        if size >= if x64 { 104 } else { 84 } {
                            // DIBSECTION: BITMAP + BITMAPINFOHEADER + masks + section.
                            for v in [40u32, section.width as u32, section.height as u32] {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                            b.extend_from_slice(&1u16.to_le_bytes());
                            b.extend_from_slice(&section.bpp.to_le_bytes());
                            let image = ((section.width.unsigned_abs() * section.bpp as u32 + 31)
                                / 32)
                                * 4
                                * section.height.unsigned_abs();
                            for v in [
                                if section.masks.is_some() { 3u32 } else { 0 },
                                image,
                                0,
                                0,
                                section.colors.len() as u32,
                                0,
                            ] {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                            let (r, g, bl) = section.masks.unwrap_or((0, 0, 0));
                            for v in [r, g, bl] {
                                b.extend_from_slice(&v.to_le_bytes());
                            }
                            // dshSection (pointer-sized, aligned), dsOffset.
                            if x64 {
                                b.extend_from_slice(&[0; 4 + 8 + 4 + 4]);
                            } else {
                                b.extend_from_slice(&[0; 8]);
                            }
                        }
                    }
                    b
                }
                Some(GdiObject::Palette(entries)) => (entries.len() as u16).to_le_bytes().to_vec(),
                _ => return ok(0),
            };
            if out == 0 {
                return ok(bytes.len() as u32);
            }
            let length = bytes.len().min(size);
            let _ = memory.write_bytes(out, &bytes[..length]);
            ok(length as u32)
        }

        // ── DC attributes ──
        "SetBkColor"
        | "SetTextColor"
        | "SetBkMode"
        | "SetROP2"
        | "SetPolyFillMode"
        | "SetStretchBltMode"
        | "SetTextAlign"
        | "SetMapMode"
        | "SetTextCharacterExtra"
        | "SetArcDirection" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(if name == "SetBkColor" || name == "SetTextColor" {
                    u32::MAX
                } else {
                    0
                });
            };
            let value = args[1];
            let slot = match name {
                "SetBkColor" => &mut dc.attrs.bk_color,
                "SetTextColor" => &mut dc.attrs.text_color,
                "SetBkMode" => &mut dc.attrs.bk_mode,
                "SetROP2" => &mut dc.attrs.rop2,
                "SetPolyFillMode" => &mut dc.attrs.poly_fill,
                "SetStretchBltMode" => &mut dc.attrs.stretch_mode,
                "SetTextAlign" => &mut dc.attrs.text_align,
                "SetArcDirection" => &mut dc.attrs.arc_direction,
                "SetTextCharacterExtra" => {
                    let previous = dc.attrs.char_extra;
                    dc.attrs.char_extra = value as i32;
                    return ok(previous as u32);
                }
                _ => {
                    let previous = dc.attrs.map_mode;
                    dc.attrs.map_mode = value;
                    match value {
                        1 => {
                            dc.attrs.window_ext = (1, 1);
                            dc.attrs.viewport_ext = (1, 1);
                        }
                        2..=6 => {
                            // Metric modes at 96 DPI with y increasing upwards.
                            let units = match value {
                                2 => 254,
                                3 => 2540,
                                4 => 100,
                                5 => 1000,
                                _ => 1440,
                            };
                            dc.attrs.window_ext = (units, units);
                            dc.attrs.viewport_ext = (96, -96);
                        }
                        _ => {}
                    }
                    return ok(previous);
                }
            };
            let previous = std::mem::replace(slot, value);
            ok(previous)
        }
        "GetBkColor" | "GetTextColor" | "GetBkMode" | "GetROP2" | "GetPolyFillMode" | "GetArcDirection"
        | "GetStretchBltMode" | "GetTextAlign" | "GetMapMode" => {
            let shared = ctx.shared.borrow();
            let Some(dc) = shared.gdi.dcs.get(&args[0]) else {
                return ok(0);
            };
            ok(match name {
                "GetBkColor" => dc.attrs.bk_color,
                "GetTextColor" => dc.attrs.text_color,
                "GetBkMode" => dc.attrs.bk_mode,
                "GetROP2" => dc.attrs.rop2,
                "GetPolyFillMode" => dc.attrs.poly_fill,
                "GetArcDirection" => dc.attrs.arc_direction,
                "GetStretchBltMode" => dc.attrs.stretch_mode,
                "GetTextAlign" => dc.attrs.text_align,
                // (MM_ANISOTROPIC for a mirrored MM_TEXT DC.)
                _ => dc.attrs.reported_map_mode(),
            })
        }
        // The colours DC_BRUSH and DC_PEN draw in (#303): the old one
        // back, CLR_INVALID for no DC.
        "SetDCBrushColor" | "SetDCPenColor" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else { return ok(u32::MAX) };
            let slot = if name == "SetDCBrushColor" { &mut dc.attrs.dc_brush_color } else { &mut dc.attrs.dc_pen_color };
            ok(std::mem::replace(slot, args[1]))
        }
        "GetDCBrushColor" | "GetDCPenColor" => {
            let shared = ctx.shared.borrow();
            let Some(dc) = shared.gdi.dcs.get(&args[0]) else { return ok(u32::MAX) };
            ok(if name == "GetDCBrushColor" { dc.attrs.dc_brush_color } else { dc.attrs.dc_pen_color })
        }
        // SetMiterLimit(hdc, FLOAT limit, PFLOAT old): the float comes in
        // XMM1 on x64 and S0 on ARM64, where the pointer moves up a
        // register.
        "SetMiterLimit" => {
            let (limit, old) = miter_args(memory, args);
            let limit = f32::from_bits(limit);
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else { return ok(0) };
            let previous = std::mem::replace(&mut dc.attrs.miter_limit, limit);
            drop(shared);
            if old != 0 {
                let _ = memory.write_u32(old, previous.to_bits());
            }
            ok(1)
        }
        "GetMiterLimit" => {
            let limit = ctx.shared.borrow().gdi.dcs.get(&args[0]).map(|dc| dc.attrs.miter_limit);
            let Some(limit) = limit else { return ok(0) };
            if args[1] != 0 {
                let _ = memory.write_u32(args[1], limit.to_bits());
            }
            ok(1)
        }
        "SetMapperFlags" => ok(0),
        "SetColorAdjustment" => ok(1),
        "SetTextJustification" => ok(1),
        "SetBrushOrgEx"
        | "SetWindowOrgEx"
        | "SetViewportOrgEx"
        | "SetWindowExtEx"
        | "SetViewportExtEx"
        | "OffsetWindowOrgEx"
        | "OffsetViewportOrgEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            let fixed_ext = matches!(name, "SetWindowExtEx" | "SetViewportExtEx")
                && !matches!(dc.attrs.map_mode, 7 | 8);
            let slot = match name {
                "SetBrushOrgEx" => &mut dc.attrs.brush_org,
                "SetWindowOrgEx" | "OffsetWindowOrgEx" => &mut dc.attrs.window_org,
                "SetViewportOrgEx" | "OffsetViewportOrgEx" => &mut dc.attrs.viewport_org,
                "SetWindowExtEx" => &mut dc.attrs.window_ext,
                _ => &mut dc.attrs.viewport_ext,
            };
            let previous = *slot;
            if !fixed_ext {
                if name.starts_with("Offset") {
                    *slot = (slot.0 + a(1), slot.1 + a(2));
                } else if !(name.ends_with("ExtEx") && (a(1) == 0 || a(2) == 0)) {
                    *slot = (a(1), a(2));
                }
            }
            if name.ends_with("ExtEx") {
                dc.attrs.fix_isotropic();
            }
            drop(shared);
            write_point(memory, args[3], previous);
            ok(1)
        }
        "ScaleWindowExtEx" | "ScaleViewportExtEx" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            let slot = if name == "ScaleWindowExtEx" {
                &mut dc.attrs.window_ext
            } else {
                &mut dc.attrs.viewport_ext
            };
            let previous = *slot;
            if matches!(dc.attrs.map_mode, 7 | 8) && a(2) != 0 && a(4) != 0 {
                *slot = (slot.0 * a(1) / a(2), slot.1 * a(3) / a(4));
                dc.attrs.fix_isotropic();
            }
            drop(shared);
            write_point(memory, args[5], previous);
            ok(1)
        }
        "GetWindowOrgEx"
        | "GetViewportOrgEx"
        | "GetWindowExtEx"
        | "GetViewportExtEx"
        | "GetCurrentPositionEx" => {
            let value = {
                let shared = ctx.shared.borrow();
                let Some(dc) = shared.gdi.dcs.get(&args[0]) else {
                    return ok(0);
                };
                match name {
                    "GetWindowOrgEx" => dc.attrs.window_org,
                    "GetViewportOrgEx" => dc.attrs.viewport_org,
                    "GetWindowExtEx" => dc.attrs.window_ext,
                    "GetViewportExtEx" => dc.attrs.viewport_ext,
                    _ => dc.attrs.pos,
                }
            };
            write_point(memory, args[1], value);
            ok(1)
        }
        "GetDCOrgEx" => {
            let origin = {
                let shared = ctx.shared.borrow();
                resolve(&shared, args[0])
                    .map(|resolved| {
                        let (ox, oy) = resolved.origin;
                        match resolved.key {
                            SurfaceKey::Window(top) => shared
                                .gui
                                .window(top)
                                .map(|w| (w.x + ox, w.y + oy))
                                .unwrap_or((ox, oy)),
                            _ => (ox, oy),
                        }
                    })
                    .unwrap_or((0, 0))
            };
            write_point(memory, args[1], origin);
            ok(1)
        }
        "LPtoDP" | "DPtoLP" => {
            mirror::refresh(&mut ctx.shared.borrow_mut(), args[0]);
            let attrs = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&args[0])
                .map(|dc| dc.attrs.clone());
            let Some(attrs) = attrs else {
                return ok(0);
            };
            let points = read_points(memory, args[1], args[2]);
            for (index, (x, y)) in points.into_iter().enumerate() {
                let point = if name == "LPtoDP" {
                    attrs.lp_to_dp(x, y)
                } else {
                    attrs.dp_to_lp(x, y)
                };
                write_point(memory, args[1] + index as u32 * 8, point);
            }
            ok(1)
        }
        "GetDeviceCaps" => {
            // The printer's page and resolution (#644).
            if let Some(value) = ctx.shared.borrow().gdi.printers.get(&args[0]).and_then(|page| page.caps(args[1])) {
                return ok(value as u32);
            }
            let bpp = ctx.shared.borrow().gdi.dc_bpp(args[0]);
            let (screen_w, screen_h) = ctx.shared.borrow().gui.screen;
            let value: i32 = match args[1] {
                0 => 0x400,                // DRIVERVERSION
                2 => 1,                    // TECHNOLOGY: DT_RASDISPLAY
                4 => screen_mm(screen_w), // HORZSIZE (mm)
                6 => screen_mm(screen_h), // VERTSIZE
                8 => screen_w,
                10 => screen_h,
                // BITSPIXEL: the display's 32 (#268), or a monochrome
                // bitmap's 1.
                12 => {
                    if bpp == 1 {
                        1
                    } else {
                        crate::win32::adapter::BITS as i32
                    }
                }
                14 => 1,      // PLANES
                16 => -1,     // NUMBRUSHES
                18 => -1,     // NUMPENS
                20 => 0,      // NUMMARKERS
                22 => 0,      // NUMFONTS
                24 => -1,     // NUMCOLORS
                26 => 0,      // PDEVICESIZE
                28 => 0xFF,   // CURVECAPS
                30 => 0xFE,   // LINECAPS
                32 => 0xFF,   // POLYGONALCAPS
                34 => 0x7807, // TEXTCAPS
                36 => 1,      // CLIPCAPS
                38 => 0x7E99, // RASTERCAPS without RC_PALETTE
                40 => 36,
                42 => 36,
                44 => 51,
                88 | 90 => 96,  // LOGPIXELSX/Y
                104 => 0,       // SIZEPALETTE
                106 => 20,      // NUMRESERVED
                108 => 24,      // COLORRES
                110..=115 => 0, // printer physical metrics
                _ => 0,
            };
            ok(value as u32)
        }

        // ── Clipping ──
        "SelectClipRgn" | "ExtSelectClipRgn" => {
            let mode = if name == "SelectClipRgn" { 5 } else { args[2] };
            let mut shared = ctx.shared.borrow_mut();
            mirror::refresh(&mut shared, args[0]);
            let region = match shared.gdi.objects.get(&args[1]) {
                Some(GdiObject::Region(region)) => Some(region.clone()),
                _ => None,
            };
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            // (A mirrored DC's clip region is mirrored, as its drawing.)
            let region = region.map(|region| dc.attrs.mirror_region(&region));
            let current = dc.attrs.clip.clone();
            let next = match (mode, region) {
                (5, region) => region,
                (_, None) => current,
                (1, Some(r)) => Some(current.map(|c| c.intersect(&r)).unwrap_or(r)),
                (2, Some(r)) => current.map(|c| c.union(&r)),
                (3, Some(r)) => current.map(|c| c.xor(&r)),
                (4, Some(r)) => current.map(|c| c.subtract(&r)),
                (_, Some(r)) => Some(r),
            };
            let kind = next.as_ref().map(region_kind).unwrap_or(2);
            dc.attrs.clip = next;
            ok(kind)
        }
        "IntersectClipRect" | "ExcludeClipRect" => {
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            let resolved_bounds = resolve(shared, args[0]).map(|r| {
                let mut bounds = r.clip.clone();
                bounds.offset(-r.origin.0, -r.origin.1);
                bounds
            });
            mirror::refresh(shared, args[0]);
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            let rect = dc.attrs.rect_to_dp(a(1), a(2), a(3), a(4));
            let base = dc
                .attrs
                .clip
                .clone()
                .or(resolved_bounds)
                .unwrap_or_else(|| Region::from_rect(Rect::new(-0x4000, -0x4000, 0x4000, 0x4000)));
            let next = if name == "IntersectClipRect" {
                base.intersect_rect(&rect)
            } else {
                base.subtract_rect(&rect)
            };
            let kind = region_kind(&next);
            dc.attrs.clip = Some(next);
            ok(kind)
        }
        "OffsetClipRgn" => {
            let mut shared = ctx.shared.borrow_mut();
            let Some(dc) = shared.gdi.dcs.get_mut(&args[0]) else {
                return ok(0);
            };
            // (Each axis by its own scale, signed: #1035.)
            let (dx, dy) = dc.attrs.offset_to_dp(a(1), a(2));
            if let Some(clip) = &mut dc.attrs.clip {
                clip.offset(dx, dy);
                return ok(region_kind(clip));
            }
            ok(1)
        }
        "GetClipBox" => {
            mirror::refresh(&mut ctx.shared.borrow_mut(), args[0]);
            let (bounds, attrs) = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                let bounds = match resolve(&shared, args[0]) {
                    Some(resolved) => {
                        let mut clip = resolved.clip.clone();
                        clip.offset(-resolved.origin.0, -resolved.origin.1);
                        clip
                    }
                    None => Region::from_rect(Rect::new(0, 0, 1, 1)),
                };
                (bounds, attrs)
            };
            let rect = bounds.bounds();
            let _ = write_rect(memory, args[1], attrs.rect_to_lp(rect));
            ok(region_kind(&bounds))
        }
        "GetClipRgn" => {
            let clip = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&args[0])
                .and_then(|dc| dc.attrs.clip.clone());
            match clip {
                Some(region) => {
                    let mut shared = ctx.shared.borrow_mut();
                    if let Some(GdiObject::Region(target)) = shared.gdi.objects.get_mut(&args[1]) {
                        *target = region;
                        return ok(1);
                    }
                    ok(u32::MAX)
                }
                None => ok(0),
            }
        }
        "PtVisible" | "RectVisible" => {
            let shared = ctx.shared.borrow();
            let Some(resolved) = resolve(&shared, args[0]) else {
                return ok(0);
            };
            let visible = if name == "PtVisible" {
                let (x, y) = resolved.ctx.pt(a(1), a(2));
                resolved.clip.contains(x, y)
            } else {
                drop(shared);
                let rect = read_rect(memory, args[1]).unwrap_or_default();
                let shared = ctx.shared.borrow();
                let Some(resolved) = resolve(&shared, args[0]) else {
                    return ok(0);
                };
                let device = resolved
                    .ctx
                    .rect(rect.left, rect.top, rect.right, rect.bottom);
                resolved.clip.intersects_rect(&device)
            };
            ok(visible as u32)
        }

        // ── Drawing ──
        "MoveToEx" => {
            let previous = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&args[0])
                .map(|dc| dc.attrs.pos);
            let Some(previous) = previous else {
                return ok(0);
            };
            write_point(memory, args[3], previous);
            update_pos(ctx, args[0], (a(1), a(2)));
            ok(1)
        }
        "LineTo" => {
            let (x, y) = (a(1), a(2));
            with_dc(ctx, memory, args[0], |target, dctx| {
                stroke_logical_as(target, dctx, &[dctx.attrs.pos, (x, y)], false, true);
            });
            update_pos(ctx, args[0], (x, y));
            ok(1)
        }
        "PolyPolyline" => {
            // Each polyline on its own (its own caps and dashes); a count
            // under two fails the call, as Wine's test_emf_PolyPolyline
            // shows Windows does.
            let counts: Vec<u32> = memory.read_bytes(args[2], args[3].min(1 << 16) as usize * 4).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            if counts.is_empty() || counts.iter().any(|&c| c < 2) {
                ctx.shared.borrow_mut().last_error = 87;
                return ok(0);
            }
            let total = counts.iter().fold(0u32, |a, &c| a.saturating_add(c));
            let points = read_points(memory, args[1], total);
            with_dc(ctx, memory, args[0], |target, dctx| {
                let mut at = 0usize;
                for &count in &counts {
                    let end = (at + count as usize).min(points.len());
                    stroke_logical(target, dctx, &points[at.min(end)..end], false);
                    at = end;
                }
            });
            ok(1)
        }
        "Polyline" | "PolylineTo" | "PolyBezier" | "PolyBezierTo" | "PolyDraw" => {
            let points = read_points(memory, args[1], args[2]);
            let mut last = None;
            with_dc(ctx, memory, args[0], |target, dctx| {
                let mut logical = Vec::new();
                if name.ends_with("To") || name == "PolyDraw" {
                    logical.push(dctx.attrs.pos);
                }
                logical.extend_from_slice(&points);
                last = logical.last().copied();
                let device: Vec<(i32, i32)> = logical.iter().map(|p| dctx.pt(p.0, p.1)).collect();
                if name.starts_with("PolyBezier") {
                    let mut flat = Vec::new();
                    let mut index = 0;
                    if let Some(first) = device.first() {
                        flat.push(*first);
                    }
                    while index + 3 < device.len() {
                        // GDI's lines for the curve, as FlattenPath gives
                        // them (#341).
                        let curve = crate::win32::gdipath::bezier_lines([
                            device[index],
                            device[index + 1],
                            device[index + 2],
                            device[index + 3],
                        ]);
                        flat.extend(curve.into_iter().skip(1));
                        index += 3;
                    }
                    stroke_polyline(target, dctx, &flat, false);
                    if let Some(end) = flat.last() {
                        if flat.len() >= 2 && !dctx.pen.region {
                            gfx::stroke_line(target, &dctx.stroke, *end, *end, true);
                        }
                    }
                } else {
                    stroke_logical(target, dctx, &logical, false);
                }
            });
            if name.ends_with("To") || name == "PolyDraw" {
                if let Some(point) = last {
                    update_pos(ctx, args[0], point);
                }
            }
            ok(1)
        }
        "Polygon" | "PolyPolygon" => {
            // Every polygon's points, then its count of them.
            let counts: Vec<u32> = if name == "Polygon" {
                vec![args[2]]
            } else {
                memory.read_bytes(args[2], args[3].min(1 << 14) as usize * 4).unwrap_or_default().chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
            };
            let total = counts.iter().fold(0u32, |a, &c| a.saturating_add(c));
            let points = read_points(memory, args[1], total);
            with_dc(ctx, memory, args[0], |target, dctx| {
                let device: Vec<(i32, i32)> = points.iter().map(|p| dctx.pt(p.0, p.1)).collect();
                let mut polygons: Vec<&[(i32, i32)]> = Vec::new();
                let mut at = 0usize;
                for &count in &counts {
                    let end = (at + count as usize).min(device.len());
                    polygons.push(&device[at.min(end)..end]);
                    at = end;
                }
                // All of them one region (Wine's dibdrv_PolyPolygon), so
                // overlaps follow the fill mode.
                let interior = gfx::polypolygon_spans(&polygons, dctx.attrs.poly_fill == 2);
                paint_shapes(target, dctx, &polygons, true, Some(interior));
            });
            ok(1)
        }
        "Rectangle" => {
            with_dc(ctx, memory, args[0], |target, dctx| {
                if dctx.stroke.is_null() && !dctx.attrs.mirrored() && (dctx.attrs.advanced || dctx.attrs.map_mode != 1) {
                    null_pen_rect(target, dctx, [a(1), a(2), a(3), a(4)]);
                    return;
                }
                let rect = dctx.rect(a(1), a(2), a(3), a(4));
                draw_rect_shape(target, dctx, rect);
            });
            ok(1)
        }
        "Ellipse" => {
            with_dc(ctx, memory, args[0], |target, dctx| {
                let rect = dctx.rect(a(1), a(2), a(3), a(4));
                draw_ellipse(target, dctx, rect);
            });
            ok(1)
        }
        "RoundRect" => {
            with_dc(ctx, memory, args[0], |target, dctx| {
                let rect = dctx.rect(a(1), a(2), a(3), a(4));
                // The corners' size in device units (lp_to_dp of the vector).
                let (o, e) = (dctx.pt(0, 0), dctx.pt(a(5), a(6)));
                draw_round_rect(target, dctx, rect, e.0 - o.0, e.1 - o.1);
            });
            ok(1)
        }
        "Arc" | "ArcTo" | "Pie" | "Chord" | "AngleArc" => {
            // AngleArc is an ArcTo of the circle round its centre, the way
            // round its sweep says (Wine's nulldrv_AngleArc).
            let angle = (name == "AngleArc").then(|| {
                let (start, sweep) = angle_arc_floats(memory, args);
                (start, sweep, angle_arc_points((a(1), a(2)), args[3], start, sweep))
            });
            if angle.is_some() && (args[3] as i32) < 0 {
                return ok(0);
            }
            let (rect, start, end) = match angle {
                Some((_, _, (from, to))) => {
                    let (x, y, r) = (a(1), a(2), args[3] as i32);
                    ([x - r, y - r, x + r, y + r], from, to)
                }
                None => ([a(1), a(2), a(3), a(4)], (a(5), a(6)), (a(7), a(8))),
            };
            let kind = match name {
                "Arc" => ArcKind::Arc,
                "Pie" => ArcKind::Pie,
                "Chord" => ArcKind::Chord,
                _ => ArcKind::To,
            };
            let set_direction = |direction: Option<u32>| {
                let mut shared = ctx.shared.borrow_mut();
                let dc = shared.gdi.dcs.get_mut(&args[0])?;
                direction.map(|d| std::mem::replace(&mut dc.attrs.arc_direction, d))
            };
            let saved = angle.and_then(|(_, sweep, _)| set_direction(Some(if sweep >= 0.0 { 1 } else { 2 })));
            with_dc(ctx, memory, args[0], |target, dctx| {
                let mut r = dctx.rect(rect[0], rect[1], rect[2], rect[3]);
                // AngleArc's circle keeps its right and bottom edge, which
                // a box's ellipse leaves out: x - r to x + r both painted,
                // round its centre, and a Pie of it would close at the
                // centre itself. Windows' AngleArc path does the same
                // ((371,229) for the circle of 100 round (300,300), #324,
                // #340).
                if angle.is_some() {
                    r.right += 1;
                    r.bottom += 1;
                }
                let from = dctx.pt(dctx.attrs.pos.0, dctx.attrs.pos.1);
                draw_arc(target, dctx, r, dctx.pt(start.0, start.1), dctx.pt(end.0, end.1), kind, from);
            });
            if saved.is_some() {
                set_direction(saved);
            }
            let pos = match angle {
                Some((start, sweep, _)) => Some(angle_arc_points((a(1), a(2)), args[3], start, sweep).1),
                None if name == "ArcTo" => arc_end(rect[0], rect[1], rect[2], rect[3], end),
                None => None,
            };
            if let Some(pos) = pos {
                update_pos(ctx, args[0], pos);
            }
            ok(1)
        }
        "SetPixel" | "SetPixelV" => {
            let color = args[3];
            let mut result = u32::MAX;
            with_dc(ctx, memory, args[0], |target, dctx| {
                let (x, y) = dctx.pt(a(1), a(2));
                let rgb = {
                    if color >> 24 == 0 {
                        colorref_to_rgb(color)
                    } else {
                        dctx.mono.foreground
                    }
                };
                target.plot(x, y, rgb, gfx::R2_COPYPEN);
                result = rgb_to_colorref(target.surface.get(x, y).unwrap_or(rgb));
            });
            ok(if name == "SetPixelV" { 1 } else { result })
        }
        "GetPixel" => {
            read_screen(&mut ctx.shared.borrow_mut(), args[0], (a(1), a(2), 1, 1), 0);
            ok(get_pixel(ctx, memory, args[0], a(1), a(2)).map_or(u32::MAX, rgb_to_colorref))
        }
        "ExtFloodFill" | "FloodFill" => {
            let surface_mode = name == "ExtFloodFill" && args[4] == 1;
            let color = args[3];
            with_dc(ctx, memory, args[0], |target, dctx| {
                let (x, y) = dctx.pt(a(1), a(2));
                let rgb = colorref_to_rgb(color & 0xFF_FFFF);
                let rgb = if target.surface.is_mono() {
                    if rgb == 0xFFFFFF {
                        rgb
                    } else {
                        0
                    }
                } else {
                    rgb
                };
                let spans = gfx::flood_spans(target.surface, target.clip, x, y, rgb, surface_mode);
                target.fill_spans(
                    &spans,
                    &dctx.fill,
                    gfx::R2_COPYPEN,
                    dctx.brush_origin(),
                    dctx.mono,
                );
            });
            ok(1)
        }
        // FillRgn(dc, region, brush); FrameRgn(dc, region, brush, w, h)
        // fills the region's frame, w by h wide (Region::frame);
        // PaintRgn(dc, region) fills it with the DC's brush, and
        // InvertRgn(dc, region) inverts it (as R2_NOT does).
        "FillRgn" | "FrameRgn" | "PaintRgn" | "InvertRgn" => {
            let region = match ctx.shared.borrow().gdi.objects.get(&args[1]) {
                Some(GdiObject::Region(region)) => region.clone(),
                _ => return ok(0),
            };
            let region = if name == "FrameRgn" { region.frame(a(3), a(4)) } else { region };
            let rop2 = if name == "InvertRgn" { 6 } else { gfx::R2_COPYPEN };
            let brush = match name {
                "PaintRgn" => ctx.shared.borrow().gdi.dcs.get(&args[0]).map_or(0, |dc| dc.attrs.brush),
                // (Any solid brush: R2_NOT takes no colour from it.)
                "InvertRgn" => STOCK_BASE,
                _ => args[2],
            };
            let fill = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.fill_of(&attrs, brush)
            };
            with_dc(ctx, memory, args[0], |target, dctx| {
                for rect in &region.rects {
                    let device = dctx.rect(rect.left, rect.top, rect.right, rect.bottom);
                    target.fill_rect(
                        device,
                        &fill,
                        rop2,
                        dctx.brush_origin(),
                        dctx.mono,
                    );
                }
            });
            ok(1)
        }
        "PatBlt" => {
            let rop = (args[5] >> 16) as u8;
            with_dc(ctx, memory, args[0], |target, dctx| {
                if std::env::var_os("OTW_TRACE_GDI").is_some() {
                    eprintln!(
                        "[gdi] PatBlt {:?} rop={rop:#x} fill={:?} origin={:?}",
                        (a(1), a(2), a(3), a(4)),
                        dctx.fill,
                        dctx.origin
                    );
                }
                let (w, h) = dctx.extent(a(1), a(2), a(3), a(4));
                let rect = dctx.blit_rect(a(1), a(2), w, h).normalized();
                target.pat_blt(rect, &dctx.fill, rop, dctx.brush_origin(), dctx.mono);
            });
            ok(1)
        }
        "BitBlt" | "StretchBlt" => {
            let (hdc, x, y, w, h, src_dc) = (args[0], a(1), a(2), a(3), a(4), args[5]);
            let (sx, sy, sw, sh, rop) = if name == "BitBlt" {
                (a(6), a(7), w, h, args[8])
            } else {
                (a(6), a(7), a(8), a(9), args[10])
            };
            blit_dcs(
                ctx,
                memory,
                hdc,
                (x, y, w, h),
                src_dc,
                (sx, sy, sw, sh),
                (rop >> 16) as u8,
                Select::All,
                name == "BitBlt",
            );
            ok(1)
        }
        // MaskBlt(dest, x, y, w, h, src, sx, sy, mask, mx, my, rop4):
        // the foreground ROP3 (rop4's bits 16-23) where the monochrome mask
        // is 1, the background one (bits 24-31) where it is 0; without a
        // mask a BitBlt with the foreground one.
        "MaskBlt" => {
            let (hdc, x, y, w, h, src_dc, sx, sy, mask, rop4) = (args[0], a(1), a(2), a(3), a(4), args[5], a(6), a(7), args[8], args[11]);
            let (fore, back) = ((rop4 >> 16) as u8, (rop4 >> 24) as u8);
            let select = if mask == 0 { Select::All } else { Select::Mask { bitmap: mask, x: a(9), y: a(10), background: back } };
            ok(blit_dcs(ctx, memory, hdc, (x, y, w, h), src_dc, (sx, sy, w, h), fore, select, true) as u32)
        }
        // PlgBlt(dest, POINT[3], src, sx, sy, w, h, mask, mx, my).
        "PlgBlt" => {
            let p = read_points(memory, args[1], 3);
            if p.len() < 3 {
                return ok(0);
            }
            let mask = (args[7] != 0).then(|| (args[7], a(8), a(9)));
            ok(plg_blt(ctx, memory, args[0], [p[0], p[1], p[2]], args[2], (a(3), a(4), a(5), a(6)), mask) as u32)
        }
        // GdiTransparentBlt (MSIMG32's TransparentBlt)(dest, x, y, w, h,
        // src, sx, sy, sw, sh, colour): a stretched copy without the
        // source's pixels of that colour; it does not mirror.
        "GdiTransparentBlt" => {
            // (Nor a source its mapping flips: Windows, #1035.)
            if a(3) < 0 || a(4) < 0 || a(8) < 0 || a(9) < 0 || source_flipped(ctx, args[5], (a(6), a(7), a(8), a(9))) {
                return ok(0);
            }
            let key = colorref_to_rgb(args[10] & 0xFF_FFFF);
            ok(blit_dcs(ctx, memory, args[0], (a(1), a(2), a(3), a(4)), args[5], (a(6), a(7), a(8), a(9)), 0xCC, Select::Transparent(key), false) as u32)
        }
        // GdiAlphaBlend (MSIMG32's AlphaBlend)(dest, x, y, w, h, src, sx,
        // sy, sw, sh, BLENDFUNCTION): the source stretched onto the
        // destination through its opacity (alpha_blend).
        "GdiAlphaBlend" => ok(alpha_blend(ctx, memory, args[0], (a(1), a(2), a(3), a(4)), args[5], (a(6), a(7), a(8), a(9)), args[10]) as u32),
        // GdiGradientFill (MSIMG32's GradientFill)(dc, TRIVERTEX array,
        // count, GRADIENT_RECT or GRADIENT_TRIANGLE array, count, mode).
        "GdiGradientFill" => ok(gradient_fill(ctx, memory, args[0], (args[1], args[2]), (args[3], args[4]), args[5]) as u32),
        "StretchDIBits" | "SetDIBitsToDevice" => {
            let (hdc, x, y, w, h) = (args[0], a(1), a(2), a(3), a(4));
            let (sx, sy, sw, sh, bits_va, info_va, usage, rop) = if name == "StretchDIBits" {
                (
                    a(5),
                    a(6),
                    a(7),
                    a(8),
                    args[9],
                    args[10],
                    args[11],
                    args[12],
                )
            } else {
                (a(5), a(6), w, h, args[9], args[10], args[11], 0x00CC_0020)
            };
            let palette = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&hdc)
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.palette_of(&attrs)
            };
            let Some(info) = read_dib_info(memory, info_va, usage, &palette) else {
                return ok(0);
            };
            let size = if info.compression == 1 || info.compression == 2 {
                info.size_image as usize
            } else {
                info.image_size()
            };
            let bits = memory.read_bytes(bits_va, size).unwrap_or_default();
            let mut source = Surface::new(info.width.abs(), info.height.abs(), 24);
            // A 32-bit DIB's alpha bytes go into a destination that keeps
            // them, as a copy from a 32-bit section does (#264).
            source.alpha = info.bpp == 32 && info.masks.is_none_or(|masks| masks == STANDARD_MASKS);
            decode_dib(
                &info,
                &bits,
                &mut source,
                0,
                info.height.unsigned_abs() as usize,
            );
            if let Some(dir) = std::env::var_os("OTW_DUMP_DIBS") {
                // Debugging: each picture drawn, as a PPM file.
                static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                eprintln!("[gdi] {name} #{n}: dest ({x},{y} {w}x{h}) src ({sx},{sy} {sw}x{sh}) dib {}x{} {}bpp", info.width, info.height, info.bpp);
                let (width, height) = (info.width.abs(), info.height.abs());
                let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
                for row in 0..height {
                    for column in 0..width {
                        let c = source.get(column, row).unwrap_or_default();
                        ppm.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
                    }
                }
                let _ = std::fs::write(std::path::Path::new(&dir).join(format!("dib{n:04}.ppm")), ppm);
            }
            // DIB source coordinates are bottom-up for positive heights;
            // StretchDIBits' are for a top-down DIB too, and a negative
            // source extent starts one further on (`mirror::
            // dib_source`: Windows, #842).
            let stretch = name == "StretchDIBits";
            let (sx, sy) = if stretch {
                mirror::dib_source(info.height.abs(), (sx, sw), (sy, sh))
            } else {
                // (SetDIBitsToDevice's ySrc counts from the DIB's bottom
                // whether it is bottom-up or top-down: from 3 for 9 of a
                // top-down one 64 high is rows 52..61, Windows, #1035.)
                (sx, info.height.abs() - sy - sh)
            };
            // (StretchDIBits answers the DIB's scan lines, whatever it
            // drew: 8 for one 8 high stretched to 4 or to nothing.)
            let lines = if stretch { info.height.abs() } else { h.abs() };
            // (And 0, drawing nothing, for a source rectangle that lies
            // wholly outside the DIB: Windows, #863, run 50361996015,
            // measured along x.)
            if stretch {
                let span = |from: i32, extent: i32| (from.min(from + extent), from.max(from + extent));
                let ((left, right), (top, bottom)) = (span(sx, sw), span(sy, sh));
                if right <= 0 || left >= info.width.abs() || bottom <= 0 || top >= info.height.abs() {
                    return ok(0);
                }
            }
            with_dc(ctx, memory, hdc, |target, dctx| {
                // (SetDIBitsToDevice's picture keeps its size: only its
                // point is mapped, #1035.)
                let (dw, dh) = if stretch { dctx.extent(x, y, w, h) } else { (w, h) };
                let fill = dctx.fill.clone();
                let params = BlitParams {
                    // (Mirrored and reflected on a mirrored DC, #805;
                    // SetDIBitsToDevice's picture is not reflected, and
                    // LAYOUT_BITMAPORIENTATIONPRESERVED changes neither:
                    // as Windows, #828.)
                    dest: if name == "SetDIBitsToDevice" { dctx.blit_rect_unreflected(x, y, dw, dh) } else { dctx.stretch_dib_dest(x, y, dw, dh) },
                    src_x: sx,
                    src_y: sy,
                    src_width: sw,
                    src_height: sh,
                    rop: (rop >> 16) as u8,
                    fill: &fill,
                    origin: dctx.brush_origin(),
                    dest_colors: dctx.mono,
                    src_background: 0xFFFFFF,
                };
                // (StretchDIBits shrinks and grows as StretchBlt does,
                // in the DC's mode, but for extents that differ by one:
                // Windows, #863.)
                let how = if stretch { gfx::Stretch::Gdi { mode: dctx.attrs.stretch_mode, by_one: false } } else { gfx::Stretch::Nearest };
                gfx::blit_stretch(target.surface, target.clip, Some(&source), &params, gfx::BlitSelect::All, how);
            });
            ok(lines as u32)
        }
        "GetBitmapBits" => ok(get_bitmap_bits(ctx, memory, args[0], args[1] as i32, args[2]) as u32),
        "SetBitmapBits" => ok(set_bitmap_bits(ctx, memory, args[0], args[1] as i32, args[2]) as u32),
        "SetDIBits" => {
            let (hdc, hbm, start, lines, bits_va, info_va, usage) = (
                args[0], args[1], args[2], args[3], args[4], args[5], args[6],
            );
            let palette = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&hdc)
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.palette_of(&attrs)
            };
            let Some(info) = read_dib_info(memory, info_va, usage, &palette) else {
                return ok(0);
            };
            // SetDIBits refuses a BI_BITFIELDS mask of 0, unlike
            // StretchDIBits and SetDIBitsToDevice (Wine's tests, #269).
            if info.masks.is_some_and(|(r, g, b)| r == 0 || g == 0 || b == 0) {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            let size = if info.compression == 1 || info.compression == 2 {
                info.size_image as usize
            } else {
                info.stride() * lines as usize
            };
            let bits = memory.read_bytes(bits_va, size).unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            sync_in(memory, shared, hbm);
            track_drawing(shared, hbm);
            if let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&hbm) {
                // The lines given are written whole (run-length encoded
                // bits: the pixels they set, not tracked).
                let (height, width) = (info.height.unsigned_abs() as usize, bitmap.surface.width.max(0) as usize);
                let rle = info.compression == 1 || info.compression == 2;
                for line in (start as usize)..(start as usize + lines as usize).min(if rle { 0 } else { height }) {
                    let y = if info.height > 0 { height - 1 - line } else { line };
                    bitmap.surface.mark_drawn(y * width..(y + 1) * width);
                }
                decode_dib(
                    &info,
                    &bits,
                    &mut bitmap.surface,
                    start as usize,
                    lines as usize,
                );
            } else {
                return ok(0);
            }
            sync_out(memory, shared, hbm);
            ok(lines)
        }
        "GetDIBits" => {
            let (hdc, hbm, start, lines, bits_va, info_va, usage) = (
                args[0], args[1], args[2], args[3], args[4], args[5], args[6],
            );
            {
                let mut shared = ctx.shared.borrow_mut();
                sync_in(memory, &mut shared, hbm);
            }
            // The bitmap's pixels, its bits per pixel and their masks (a
            // DIB section's own; a DDB's BI_RGB ones).
            let (surface, source_bpp, source_masks) = match ctx.shared.borrow().gdi.objects.get(&hbm) {
                Some(GdiObject::Bitmap(bitmap)) => match &bitmap.dib {
                    Some(section) => (bitmap.surface.clone(), section.bpp, section.masks),
                    None => (bitmap.surface.clone(), ddb_bpp(&bitmap.surface), None),
                },
                _ => return ok(0),
            };
            let _ = hdc;
            let header_size = memory.read_u32(info_va).unwrap_or(40);
            let requested_bpp = read_u16(memory, info_va + 14);
            if bits_va == 0 && requested_bpp == 0 {
                // Fill in the header describing the bitmap: BI_BITFIELDS
                // for 16 and 32 bits, the masks not yet (Wine's tests).
                // (A section of 8 bits or fewer still reads as a DDB:
                // GetDIBits does not give back its own colour table.)
                let bpp = if matches!(source_bpp, 16 | 32) { source_bpp } else { ddb_bpp(&surface) };
                let stride = ((surface.width as u32 * bpp as u32 + 31) / 32) * 4;
                let mut header = Vec::with_capacity(40);
                for v in [header_size, surface.width as u32, surface.height as u32] {
                    header.extend_from_slice(&v.to_le_bytes());
                }
                header.extend_from_slice(&1u16.to_le_bytes());
                header.extend_from_slice(&bpp.to_le_bytes());
                let compression = if bpp == 16 || bpp == 32 { 3u32 } else { 0 };
                for v in [compression, stride * surface.height as u32, 0, 0, 0, 0] {
                    header.extend_from_slice(&v.to_le_bytes());
                }
                let _ = memory.write_bytes(info_va, &header[..(header_size as usize).min(40)]);
                return ok(1);
            }
            let bpp = if requested_bpp == 0 {
                24
            } else {
                requested_bpp
            };
            let width = read_i32(memory, info_va + 4);
            let height = read_i32(memory, info_va + 8);
            let compression = memory.read_u32(info_va + 16).unwrap_or(0);
            if compression == 3 && bpp != 16 && bpp != 32 {
                return ok(0);
            }
            // The caller's header says how its pixels are laid out: a depth
            // GDI does not know, or a picture larger than any bitmap may
            // be, fails the call (0) with no buffer made for it (#348).
            if !matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32) || width < 0 || !crate::win32::gfx::surface_fits(width, height.saturating_abs()) {
                return ok(0);
            }
            // The masks GetDIBits writes where the colours start: the
            // bitmap's own (555 or 888 for BI_RGB) when it is as deep as
            // asked, whatever compression was asked for; with BI_BITFIELDS
            // and another depth the caller's masks, BI_RGB's if one is 0.
            // The pixels are laid out by them only for BI_BITFIELDS (#269).
            let masks = if usage == 0 && bpp == source_bpp && matches!(bpp, 16 | 32) {
                Some(masks_of(source_bpp, source_masks))
            } else if compression == 3 {
                let mut read = |at: u32| memory.read_u32(info_va + at).unwrap_or(0);
                let caller = (read(40), read(44), read(48));
                Some(if caller.0 != 0 && caller.1 != 0 && caller.2 != 0 { caller } else { masks_of(bpp, None) })
            } else {
                None
            };
            // Only where the caller has room for them: after a header
            // asking for BI_BITFIELDS (its BITMAPINFO carries three masks),
            // or in a V4/V5 header's own mask fields. A BI_RGB request's
            // BITMAPINFOHEADER may end at the first colour: Qt's 32-bit
            // GetDIBits into a 44-byte BITMAPINFO on its stack got 8 bytes
            // past it, broke the /GS cookie and NotepadNext ended with
            // 0xC0000409 when it made a message box's icon (#383).
            if let Some((r, g, b)) = masks.filter(|_| header_size >= 40 && (compression == 3 || header_size >= 52)) {
                for (at, mask) in [(40, r), (44, g), (48, b)] {
                    let _ = memory.write_u32(info_va + at, mask);
                }
            }
            let colors = match bpp {
                1 => {
                    if surface.is_mono() {
                        vec![0x000000, 0xFFFFFF]
                    } else {
                        // Existing table supplied by caller is honoured when non-trivial.
                        vec![0x000000, 0xFFFFFF]
                    }
                }
                4 => vga_palette(),
                8 => halftone_palette(),
                _ => Vec::new(),
            };
            let table_va = info_va + header_size;
            // Write the colour table.
            if bpp <= 8 {
                let mut table = Vec::new();
                for (index, color) in colors.iter().enumerate() {
                    if usage == 1 {
                        table.extend_from_slice(&(index as u16).to_le_bytes());
                    } else {
                        table.extend_from_slice(&[
                            *color as u8,
                            (color >> 8) as u8,
                            (color >> 16) as u8,
                            0,
                        ]);
                    }
                }
                let _ = memory.write_bytes(table_va, &table);
            }
            let info = DibInfo {
                width: if width == 0 { surface.width } else { width },
                height: if height == 0 { surface.height } else { height },
                bpp,
                compression: if compression == 3 { 3 } else { 0 },
                size_image: 0,
                header_size,
                colors: colors.clone(),
                color_count: colors.len(),
                masks: if compression == 3 { masks } else { None },
                table_va,
            };
            // Update biSizeImage / biClrUsed.
            let _ = memory.write_u32(info_va + 20, info.image_size() as u32);
            if bits_va == 0 {
                return ok(lines);
            }
            // (No more lines than the picture has after `start`.)
            let lines = lines.min(info.height.unsigned_abs().saturating_sub(start));
            let bits = encode_dib(&info, &surface, start as usize, lines as usize);
            let _ = memory.write_bytes(bits_va, &bits);
            ok(lines.min(info.height.unsigned_abs().saturating_sub(start)))
        }
        "GetDIBColorTable" | "SetDIBColorTable" => {
            let (hdc, start, entries, table) =
                (args[0], args[1] as usize, args[2] as usize, args[3]);
            let bitmap = ctx
                .shared
                .borrow()
                .gdi
                .dcs
                .get(&hdc)
                .map(|dc| dc.attrs.bitmap);
            let Some(bitmap) = bitmap else {
                return ok(0);
            };
            if name == "GetDIBColorTable" {
                let colors = match ctx.shared.borrow().gdi.objects.get(&bitmap) {
                    Some(GdiObject::Bitmap(Bitmap {
                        dib: Some(section), ..
                    })) => section.colors.clone(),
                    _ => return ok(0),
                };
                let end = (start + entries).min(colors.len());
                let mut bytes = Vec::new();
                for color in colors.iter().take(end).skip(start) {
                    bytes.extend_from_slice(&[
                        *color as u8,
                        (color >> 8) as u8,
                        (color >> 16) as u8,
                        0,
                    ]);
                }
                let _ = memory.write_bytes(table, &bytes);
                ok(end.saturating_sub(start) as u32)
            } else {
                let bytes = memory.read_bytes(table, entries * 4).unwrap_or_default();
                let mut shared = ctx.shared.borrow_mut();
                let shared = &mut *shared;
                let mut changed = 0;
                if let Some(GdiObject::Bitmap(Bitmap {
                    dib: Some(section), ..
                })) = shared.gdi.objects.get_mut(&bitmap)
                {
                    for (index, chunk) in bytes.chunks_exact(4).enumerate() {
                        if let Some(slot) = section.colors.get_mut(start + index) {
                            *slot =
                                (chunk[2] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[0] as u32;
                            changed += 1;
                        }
                    }
                }
                sync_in(memory, shared, bitmap);
                ok(changed)
            }
        }

        // ── Text ──
        "TextOutA" | "ExtTextOutA" | "ExtTextOutW" => {
            let (hdc, x, y) = (args[0], a(1), a(2));
            let (options, rect_va, text_va, length, dx_va) = if name == "TextOutA" {
                (0, 0, args[3], args[4], 0)
            } else {
                (args[3], args[4], args[5], args[6], args[7])
            };
            let length = length.min(4096) as usize;
            let text: Vec<u8> = if name == "ExtTextOutW" {
                memory
                    .read_bytes(text_va, length * 2)
                    .unwrap_or_default()
                    .chunks_exact(2)
                    .map(|c| if c[1] == 0 { c[0] } else { b'?' })
                    .collect()
            } else {
                memory.read_bytes(text_va, length).unwrap_or_default()
            };
            let rect = read_rect(memory, rect_va);
            // ETO_PDY: lpDx holds pairs, each character's x and how far
            // up the pen moves after it.
            let pdy = options & crate::win32::ttfont::ETO_PDY != 0;
            let read: Option<Vec<i32>> = if dx_va != 0 {
                memory.read_bytes(dx_va, length * if pdy { 8 } else { 4 }).map(|bytes| {
                    bytes
                        .chunks_exact(4)
                        .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                        .collect()
                })
            } else {
                None
            };
            let (dx, rises) = split_pdy(read, pdy);
            let mut new_pos = None;
            if std::env::var_os("OTW_TRACE_GDI").is_some() {
                eprintln!("[gdi] {name} hdc={hdc:#x} at ({x},{y}) opts={options:#x} rect={rect:?} text={:?}", String::from_utf8_lossy(&text));
            }
            with_dc(ctx, memory, hdc, |target, dctx| {
                if std::env::var_os("OTW_TRACE_GDI").is_some() {
                    eprintln!(
                        "[gdi]   origin={:?} bk={:06x} fg={:06x} mode={} clip={:?}",
                        dctx.origin,
                        dctx.bk_color(),
                        dctx.text_color(),
                        dctx.attrs.bk_mode,
                        target.clip.bounds()
                    );
                }
                let align = dctx.attrs.text_align;
                let (lx, ly) = if align & 1 != 0 {
                    dctx.attrs.pos
                } else {
                    (x, y)
                };
                let face = dctx.face;
                let width = match &dx {
                    Some(widths) => widths.iter().sum(),
                    None => face.text_width(&text) + dctx.attrs.char_extra * text.len() as i32,
                };
                // (Left to right where a mirrored DC's run lies, #805.)
                let (sx, mut sy) = dctx.text_left(lx, ly, align, width);
                match align & 24 {
                    8 => sy -= face.height,
                    24 => sy -= face.ascent,
                    _ => {}
                }
                let opaque = rect.filter(|_| options & 2 != 0);
                let clip_rect = rect.filter(|_| options & 4 != 0);
                if let Some(r) = opaque {
                    let device = dctx.rect(r.left, r.top, r.right, r.bottom);
                    target.fill_rect(
                        device,
                        &Fill::Solid(dctx.bk_color()),
                        gfx::R2_COPYPEN,
                        (0, 0),
                        dctx.mono,
                    );
                }
                let clip = match clip_rect {
                    Some(r) => target
                        .clip
                        .intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)),
                    None => target.clip.clone(),
                };
                let mut sub = Target {
                    surface: target.surface,
                    clip: &clip,
                };
                text_run_rising(&mut sub, dctx, sx, sy, &text, dx.as_deref(), &rises, opaque);
                if align & 1 != 0 {
                    new_pos = Some(updated_pos(align, (lx, ly), width));
                }
            });
            if let Some(pos) = new_pos {
                update_pos(ctx, hdc, pos);
            }
            ok(1)
        }
        "GetTextExtentPointA" | "GetTextExtentPoint32A" => {
            let text = memory
                .read_bytes(args[1], (args[2] as usize).min(4096))
                .unwrap_or_default();
            let (w, h) = text_extent(ctx, args[0], &text);
            write_point(memory, args[3], (w, h));
            ok(1)
        }
        "GetTextMetricsA" => {
            let font = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.font(attrs.font)
            };
            let metrics = textmetric_bytes(&font);
            if std::env::var_os("OTW_TRACE_GDI").is_some() {
                let height = i32::from_le_bytes([metrics[0], metrics[1], metrics[2], metrics[3]]);
                eprintln!("[gdi] GetTextMetrics dc={:#x} face={:?} height={height}", args[0], String::from_utf8_lossy(&font.face));
            }
            let _ = memory.write_bytes(args[1], &metrics);
            ok(1)
        }
        "GetTextFaceA" => {
            let font = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.font(attrs.font)
            };
            let mut face = font.face.clone();
            if args[2] != 0 {
                face.truncate((args[1] as usize).saturating_sub(1));
                let _ = write_cstr(memory, args[2], &face);
            }
            ok(face.len() as u32 + 1)
        }
        "GetCharWidthA" => {
            let face = {
                let shared = ctx.shared.borrow();
                let attrs = shared
                    .gdi
                    .dcs
                    .get(&args[0])
                    .map(|dc| dc.attrs.clone())
                    .unwrap_or_default();
                shared.gdi.font(attrs.font).face()
            };
            let mut bytes = Vec::new();
            for code in args[1]..=args[2].min(args[1] + 1024) {
                bytes.extend_from_slice(&face.advance(code.min(255) as u8).to_le_bytes());
            }
            let _ = memory.write_bytes(args[3], &bytes);
            ok(1)
        }
        "GetTextCharset" => ok(0),
        "EnumFontFamiliesA" | "EnumFontFamiliesExA" => {
            let filter = if name == "EnumFontFamiliesA" && args[1] != 0 {
                Some(read_cstr(memory, args[1]))
            } else if name == "EnumFontFamiliesExA" && args[1] != 0 {
                let face = memory.read_bytes(args[1] + 28, 32).unwrap_or_default();
                let end = face.iter().position(|b| *b == 0).unwrap_or(face.len());
                Some(face[..end].to_vec())
            } else {
                None
            };
            ok(enum_font_families(ctx, memory, filter, args[2], args[3], false))
        }

        // ── Printing ──
        "StartDocA" => ok(u32::MAX),
        "EndDoc" | "StartPage" | "EndPage" | "AbortDoc" | "SetAbortProc" => ok(0),
        "Escape" => ok(0),
        _ => None,
    }
}

/// `BitBlt`/`StretchBlt` between two DCs; with `select`, `MaskBlt`'s
/// mask (a bitmap handle, its (x, y) and the background operation) or
/// `TransparentBlt`'s colour. `bit_blt`: BitBlt (or MaskBlt), not a
/// stretching call.
#[allow(clippy::too_many_arguments)]
fn blit_dcs(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    dest: (i32, i32, i32, i32),
    src_dc: u32,
    src: (i32, i32, i32, i32),
    rop: u8,
    select: Select,
    bit_blt: bool,
) -> bool {
    let mask = match select {
        Select::Mask { bitmap, .. } => match mask_surface(memory, ctx, bitmap) {
            Some(mask) => Some(mask),
            None => return false,
        },
        _ => None,
    };
    let uses_source = gfx::rop_uses_source(rop)
        || matches!(select, Select::Transparent(_))
        || matches!(select, Select::Mask { background, .. } if gfx::rop_uses_source(background));
    with_two_surfaces(ctx, memory, hdc, uses_source.then_some(src_dc), src, |surface, clip, dst, source| {
        let (x, y, w, h) = dest;
        // (Each extent from the mapped corners, signed; a source's from
        // its own DC's mapping, so a BitBlt between DCs that map its
        // size differently stretches: Windows, #1035.)
        let (dw, dh) = dst.extent(x, y, w, h);
        // (On a mirrored DC, mirrored and the picture reflected, #805;
        // kept as it is with LAYOUT_BITMAPORIENTATIONPRESERVED, which
        // BitBlt from a mirrored DC ignores and StretchBlt does not: as
        // Windows, #828.)
        let source_mirrored = bit_blt && source.as_ref().is_some_and(|(_, info)| info.attrs.mirrored());
        let mut dest_rect = dst.blit_dest(x, y, dw, dh, source_mirrored);
        let flipped = match &source {
            Some((_, info)) if bit_blt && matches!(select, Select::All) => dst.flipped_bit_blt(info, (x, y, w, h), (src.0, src.1)),
            _ => None,
        };
        let (src_surface, src_x, src_y, src_w, src_h, src_bk) = match source {
            Some((surface, info)) if flipped.is_some() => {
                let (to, from) = flipped.unwrap_or_default();
                dest_rect = to;
                (Some(surface), from.left, from.top, from.width(), from.height(), info.mono.background)
            }
            // StretchBlt (and the calls that stretch as it does): where
            // Windows puts extents of either sign (#842). BitBlt between
            // a mirrored DC and an unmirrored one goes the same way, its
            // source as wide as its destination (#863: to 18, -8 of a
            // mirrored DC from an unmirrored one's 0 is that one's first
            // pixel alone).
            Some((surface, info)) if !bit_blt || info.attrs.mirrored() != dst.attrs.mirrored() || info.extent(src.0, src.1, src.2, src.3) != (dw, dh) => {
                let (sw, sh) = info.extent(src.0, src.1, src.2, src.3);
                let (to, from) = mirror::stretch_rects(dst.device_extent(x, y, dw, dh, true), info.device_extent(src.0, src.1, sw, sh, false));
                dest_rect = to;
                (Some(surface), from.left, from.top, from.width(), from.height(), info.mono.background)
            }
            Some((surface, info)) => {
                let from = info.blit_rect(src.0, src.1, dw, dh);
                (Some(surface), from.left, from.top, from.width(), from.height(), info.mono.background)
            }
            None => {
                dest_rect = dest_rect.normalized();
                (None, 0, 0, dest_rect.width(), dest_rect.height(), 0xFFFFFF)
            }
        };
        // Which source pixels make each destination pixel: Windows' own
        // rules for BitBlt and StretchBlt (#863), in the destination's
        // SetStretchBltMode; TransparentBlt's own (gfx::Stretch::Centre).
        let stretch = match select {
            Select::Transparent(_) => {
                // (Into a mapping that turns it round, both axes by
                // their exact ends: Windows, #1045.)
                let q = |v: f64| (v * 16.0 + 0.5).floor() as i64;
                let (near, far) = (dst.pt_sixteenths(x, y), dst.pt_sixteenths(x.wrapping_add(w), y.wrapping_add(h)));
                let ends = |a: f64, b: f64| (q(a.min(b)), (q(b) - q(a)).abs(), b < a);
                let (across, down) = (ends(near.0, far.0), ends(near.1, far.1));
                let turned = (across.2 || down.2) && !dst.attrs.mirrored();
                gfx::Stretch::Centre { x: turned.then_some(across), y: turned.then_some(down) }
            }
            _ => gfx::Stretch::Gdi { mode: dst.attrs.stretch_mode, by_one: true },
        };
        let fill = dst.fill.clone();
        // TransparentBlt makes a monochrome source black and white
        // whatever the destination's colours.
        let dest_colors = match select {
            Select::Transparent(_) => MonoColors { foreground: 0, background: 0xFF_FFFF },
            _ => dst.mono,
        };
        let params = BlitParams {
            dest: dest_rect,
            src_x,
            src_y,
            src_width: src_w,
            src_height: src_h,
            rop,
            fill: &fill,
            origin: dst.brush_origin(),
            dest_colors,
            src_background: src_bk,
        };
        let select = match (select, mask.as_ref()) {
            (Select::Mask { x, y, background, .. }, Some(mask)) => gfx::BlitSelect::Mask { mask, x, y, background },
            (Select::Transparent(key), _) => gfx::BlitSelect::Transparent(key),
            _ => gfx::BlitSelect::All,
        };
        gfx::blit_stretch(surface, clip, src_surface, &params, select, stretch);
    })
}

/// Whether the mapping of the DC `hdc` turns the logical rectangle
/// `rect` round along either axis (TransparentBlt and AlphaBlend fail on
/// such a source: Windows, #1035).
fn source_flipped(ctx: &ApiContext, hdc: u32, rect: (i32, i32, i32, i32)) -> bool {
    let shared = ctx.shared.borrow();
    resolve(&shared, hdc).is_some_and(|s| {
        let (w, h) = s.ctx.extent(rect.0, rect.1, rect.2, rect.3);
        w < 0 || h < 0
    })
}

/// The rows of its source a blit from `sy` for `sh` rows may read: a
/// negative extent's go one further (StretchBlt's start there, #842).
fn source_rows(sy: i32, sh: i32) -> (i32, i32) {
    (sy.min(sy + sh), sy.max(sy + sh) + i32::from(sh < 0))
}

/// A surface's width, height and bits per pixel.
fn surface_size(shared: &SharedState, key: SurfaceKey) -> Option<(i32, i32, u16)> {
    let surface = match key {
        SurfaceKey::Window(hwnd) => shared.gdi.surfaces.get(&hwnd)?,
        SurfaceKey::Bitmap(handle) => shared.gdi.bitmap_surface(handle)?,
        SurfaceKey::Screen => &shared.gdi.screen,
    };
    Some((surface.width, surface.height, surface.bits_per_pixel))
}

/// A bitmap's pixels as GetBitmapBits and SetBitmapBits lay them out:
/// its own bits per pixel, rows top-down, each a whole number of 16-bit
/// words; the DibInfo (top-down, rows of 32-bit words) its rows encode
/// and decode with, and the bytes of a row.
fn bitmap_bits_layout(bitmap: &Bitmap) -> (DibInfo, usize) {
    let surface = &bitmap.surface;
    let (bpp, colors, masks) = match &bitmap.dib {
        Some(section) => (section.bpp, section.colors.clone(), section.masks),
        None => (ddb_bpp(surface), if surface.is_mono() { vec![0, 0xFF_FFFF] } else { Vec::new() }, None),
    };
    let info = DibInfo {
        width: surface.width,
        height: -surface.height,
        bpp,
        compression: if masks.is_some() { 3 } else { 0 },
        size_image: 0,
        header_size: 40,
        color_count: colors.len(),
        colors,
        masks,
        table_va: 0,
    };
    let stride = (surface.width.max(0) as usize * bpp as usize).div_ceil(16) * 2;
    (info, stride)
}

/// `GetBitmapBits(bitmap, count, bits)`: up to `count` bytes of the
/// bitmap's pixels (a negative or larger count: all of them) into
/// `bits`, as [`bitmap_bits_layout`] lays them out: a 32-bit bitmap's
/// alpha bytes too (#265). The bytes copied; with no `bits` the size of
/// them all; 0 for a handle that is not a bitmap. (Wine's
/// NtGdiGetBitmapBits.)
fn get_bitmap_bits(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, count: i32, bits: u32) -> i32 {
    let mut shared = ctx.shared.borrow_mut();
    sync_in(memory, &mut shared, handle);
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&handle) else { return 0 };
    let (info, stride) = bitmap_bits_layout(bitmap);
    let all = stride * bitmap.surface.height.max(0) as usize;
    if bits == 0 {
        return all as i32;
    }
    let count = if count < 0 || count as usize > all { all } else { count as usize };
    let lines = count.div_ceil(stride.max(1));
    let encoded = encode_dib(&info, &bitmap.surface, 0, lines);
    let words = info.stride();
    let mut out = Vec::with_capacity(lines * stride);
    for row in encoded.chunks(words.max(1)) {
        out.extend_from_slice(&row[..stride.min(row.len())]);
    }
    out.truncate(count);
    if memory.write_bytes(bits, &out).is_none() {
        return 0;
    }
    count as i32
}

/// `SetBitmapBits(bitmap, count, bits)`: the bitmap's pixels from up to
/// `count` bytes at `bits` (a negative count taken as positive), laid
/// out as [`bitmap_bits_layout`] says: a 32-bit bitmap's alpha bytes
/// too (#265). Of a last row given in part only its whole pixels change.
/// The bytes used; 0 without bits or a bitmap. (Wine's
/// NtGdiSetBitmapBits.)
fn set_bitmap_bits(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, count: i32, bits: u32) -> i32 {
    if bits == 0 {
        return 0;
    }
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    sync_in(memory, shared, handle);
    track_drawing(shared, handle);
    let Some(GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get_mut(&handle) else { return 0 };
    let (info, stride) = bitmap_bits_layout(bitmap);
    let count = (count.unsigned_abs() as usize).min(stride * bitmap.surface.height.max(0) as usize);
    let Some(data) = memory.read_bytes(bits, count) else { return 0 };
    let lines = count.div_ceil(stride.max(1));
    let words = info.stride();
    let mut rows = vec![0u8; lines * words];
    for (to, from) in rows.chunks_mut(words.max(1)).zip(data.chunks(stride.max(1))) {
        to[..from.len()].copy_from_slice(from);
    }
    let width = bitmap.surface.width.max(0) as usize;
    let mut decoded = Surface::new(width as i32, lines as i32, bitmap.surface.bits_per_pixel);
    decoded.alpha = bitmap.surface.alpha;
    let mut part = info.clone();
    part.height = -(lines as i32);
    decode_dib(&part, &rows, &mut decoded, 0, lines);
    // The whole pixels the bytes cover.
    let pixels = ((count / stride.max(1)) * width + ((count % stride.max(1)) * 8 / info.bpp.max(1) as usize).min(width)).min(decoded.pixels.len());
    bitmap.surface.pixels[..pixels].copy_from_slice(&decoded.pixels[..pixels]);
    bitmap.surface.mark_drawn(0..pixels);
    sync_out(memory, shared, handle);
    count as i32
}

/// A device-dependent bitmap's bits per pixel: 1 (monochrome), 32 (it
/// keeps alpha) or 24.
fn ddb_bpp(surface: &Surface) -> u16 {
    match () {
        _ if surface.is_mono() => 1,
        _ if surface.alpha => 32,
        _ => 24,
    }
}

/// The DIB section behind a bitmap handle.
fn section_of(shared: &SharedState, handle: u32) -> Option<DibSection> {
    match shared.gdi.objects.get(&handle) {
        Some(GdiObject::Bitmap(Bitmap { dib: Some(section), .. })) => Some(section.clone()),
        _ => None,
    }
}

/// Whether a DIB section's pixels have an alpha byte: 32 bits, BI_RGB or
/// the standard BI_BITFIELDS masks.
fn has_alpha_byte(section: &DibSection) -> bool {
    section.bpp == 32 && section.masks.is_none_or(|masks| masks == STANDARD_MASKS)
}

/// BI_BITFIELDS masks of a 32-bit pixel laid out as BI_RGB's.
const STANDARD_MASKS: (u32, u32, u32) = (0xFF_0000, 0xFF00, 0xFF);

/// `GdiAlphaBlend` (MSIMG32's `AlphaBlend`): the source rectangle `src`
/// stretched (nearest pixel) onto `dest` and blended into it by the
/// BLENDFUNCTION `function` (BlendOp, BlendFlags, SourceConstantAlpha,
/// AlphaFormat from the low byte up), each pixel by [`gfx::blend_pixel`].
///
/// As Windows (Wine's tests of it) it fails, drawing nothing, for a
/// BlendOp other than AC_SRC_OVER (0), an AlphaFormat other than 0 or
/// AC_SRC_ALPHA (1), negative extents (it does not mirror), a source
/// rectangle not inside the source's surface, overlapping rectangles on
/// one DC, and AC_SRC_ALPHA with a source that is not 32 bits a pixel (a
/// DIB section of another depth, a monochrome bitmap; colour DDBs are
/// the display's 32 bits, as on Windows).
///
/// The source's alpha is its pixels' top byte when its surface keeps
/// alpha (a 32-bit DIB section or bitmap); other sources count as opaque
/// (255). Into a destination that keeps alpha its pixels' alpha is
/// blended too; the pixels not drawn keep theirs.
#[allow(clippy::too_many_arguments)]
fn alpha_blend(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    dest: (i32, i32, i32, i32),
    src_dc: u32,
    src: (i32, i32, i32, i32),
    function: u32,
) -> bool {
    let (op, constant, format) = (function as u8, (function >> 16) as u8, (function >> 24) as u8);
    if op != 0 || format & !1 != 0 || dest.2 < 0 || dest.3 < 0 || src.2 < 0 || src.3 < 0 {
        return false;
    }
    let blend = gfx::Blend { constant, per_pixel: format & 1 != 0 };
    let source_alpha = {
        let shared = ctx.shared.borrow();
        let (Some(d), Some(s)) = (resolve(&shared, hdc), resolve(&shared, src_dc)) else {
            return false;
        };
        let Some((width, height, bpp)) = surface_size(&shared, s.key) else {
            return false;
        };
        let (sx, sy) = s.ctx.pt(src.0, src.1);
        // (A source its mapping flips fails too: Windows, #1035.)
        let (sw, sh) = s.ctx.extent(src.0, src.1, src.2, src.3);
        if sx < 0 || sy < 0 || sw < 0 || sh < 0 || sx + sw > width || sy + sh > height {
            return false;
        }
        if hdc == src_dc {
            let (dx, dy) = d.ctx.pt(dest.0, dest.1);
            let (dw, dh) = d.ctx.extent(dest.0, dest.1, dest.2, dest.3);
            if !Rect::new(sx, sy, sx + sw, sy + sh).intersect(&Rect::new(dx, dy, dx + dw, dy + dh).normalized()).is_empty() {
                return false;
            }
        }
        let source_section = s.dib.and_then(|handle| section_of(&shared, handle));
        // OTW makes colour DDBs other than 32-bit ones 24-bit surfaces;
        // on Windows they are the display's 32 bits. A DIB section's own
        // count is exact.
        let bpp = source_section.as_ref().map_or(if bpp == 1 { 1 } else { 32 }, |section| section.bpp);
        if blend.per_pixel && bpp != 32 {
            return false;
        }
        // The source alpha bytes that count: all of them with
        // AC_SRC_ALPHA; without it not a BI_BITFIELDS section's (as
        // Windows, its alpha is taken as 255 for the destination's).
        source_section.is_none_or(|section| blend.per_pixel || section.masks.is_none())
    };
    with_two_surfaces(ctx, memory, hdc, Some(src_dc), src, |surface, clip, dst, source| {
        let Some((source, info)) = source else { return };
        let (px, py) = dst.pt(dest.0, dest.1);
        // (The destination's extents from its mapped corners, signed: a
        // flipped one placed as StretchBlt's and its picture reflected,
        // #1035.)
        let (dw, dh) = dst.extent(dest.0, dest.1, dest.2, dest.3);
        let (sx, sy) = info.pt(src.0, src.1);
        let (sw, sh) = info.extent(src.0, src.1, src.2, src.3);
        if dw == 0 || dh == 0 || sw <= 0 || sh <= 0 {
            return;
        }
        let (to, _) = mirror::stretch_rects((px, py, dw, dh), (0, 0, sw, sh));
        let (flip_x, flip_y) = (to.right < to.left, to.bottom < to.top);
        let to = to.normalized();
        let (dx, dy, dw, dh) = (to.left, to.top, to.width(), to.height());
        // Each destination pixel takes the source pixel under its centre,
        // growing or shrinking (Windows, #1035): a reflected axis is
        // walked from its far end.
        let centre = |j: i32, n: i32, m: i32, flip: bool| {
            let j = if flip { m - 1 - j } else { j };
            ((2 * j as i64 + 1) * n as i64 / (2 * m as i64)) as i32
        };
        let source_alpha = source_alpha && source.alpha;
        let region = clip.intersect_rect(&to.intersect(&surface.bounds()));
        for band in &region.rects {
            for y in band.top..band.bottom {
                let source_y = sy + centre(y - dy, sh, dh, flip_y);
                for x in band.left..band.right {
                    let source_x = sx + centre(x - dx, sw, dw, flip_x);
                    let Some(colour) = source.get(source_x, source_y) else { continue };
                    let alpha = if source_alpha { (colour >> 24) as u8 } else { 255 };
                    let below = surface.pixels[(y * surface.width + x) as usize];
                    let (blended, blended_alpha) = gfx::blend_pixel(below & 0xFF_FFFF, (below >> 24) as u8, colour & 0xFF_FFFF, alpha, blend);
                    // (A destination without alpha drops it.)
                    surface.put(x, y, blended | (blended_alpha as u32) << 24);
                }
            }
        }
    })
}

/// `GdiGradientFill` (MSIMG32's `GradientFill`): the rectangles or
/// triangles of `mesh` (GRADIENT_RECTs or GRADIENT_TRIANGLEs, `mesh.1` of
/// them, indices into the `vertices.1` TRIVERTEXes at `vertices.0`),
/// each shaded between its vertices' colours as [`gradient::fill`] does,
/// the vertices moved through the DC's mapping mode and transform and
/// the pixels clipped to the DC's clip.
///
/// As Windows (Wine's gdi32 GdiGradientFill and NtGdiGradientFill, and
/// its tests of Windows): not a DC, no vertices or no mesh, or a mode
/// past GRADIENT_FILL_TRIANGLE fail with ERROR_INVALID_PARAMETER; an
/// index past the vertices fails without setting an error. A triangle
/// without area that has pixels to draw makes the call fail but the
/// others are drawn; rectangles never fail.
///
/// Into a 32-bit BI_RGB destination the alpha is interpolated and
/// written; into one made with BI_BITFIELDS it is 0 ("Windows bug: no
/// alpha on a8r8g8b8 created with bitfields", Wine's dibdrv). 16-bit
/// destinations are dithered to 5 bits a channel, paletted ones to the
/// nearest palette entry of 27 colours.
fn gradient_fill(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    vertices: (u32, u32),
    mesh: (u32, u32),
    mode: u32,
) -> bool {
    const ERROR_INVALID_PARAMETER: u32 = 87;
    // More than Windows could allocate for one call.
    const LIMIT: u32 = 1 << 24;
    let invalid = || {
        ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
        false
    };
    if !ctx.shared.borrow().gdi.dcs.contains_key(&hdc) {
        return invalid();
    }
    let Some(mode) = gradient::Mode::from_raw(mode).filter(|_| vertices.0 != 0 && vertices.1 != 0 && mesh.0 != 0 && mesh.1 != 0) else {
        return invalid();
    };
    if vertices.1 > LIMIT || mesh.1 > LIMIT {
        return false;
    }
    let Some(raw) = memory.read_bytes(mesh.0, mesh.1 as usize * mode.indices() * 4) else {
        return false;
    };
    let indices: Vec<usize> = raw.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).collect();
    if indices.iter().any(|&index| index >= vertices.1 as usize) {
        return false;
    }
    let Some(raw) = memory.read_bytes(vertices.0, vertices.1 as usize * 16) else {
        return false;
    };
    let mut points: Vec<gradient::Vertex> = raw.chunks_exact(16).map(gradient::Vertex::from_bytes).collect();
    // What the destination's pixels are: a DIB section's own format, else
    // a window's, the screen's and colour bitmaps' 8 bits a channel.
    let (format, no_alpha) = {
        let shared = ctx.shared.borrow();
        let section = resolve(&shared, hdc).and_then(|d| d.dib).and_then(|handle| section_of(&shared, handle));
        match section {
            Some(section) if section.bpp <= 8 => (gradient::Format::Paletted, false),
            Some(section) if section.bpp == 16 => (gradient::Format::Rgb555, false),
            Some(section) => (gradient::Format::Argb, section.masks.is_some()),
            None => (gradient::Format::Argb, false),
        }
    };
    if no_alpha {
        points.iter_mut().for_each(|point| point.alpha = 0);
    }
    let mut drawn = true;
    let done = with_two_surfaces(ctx, memory, hdc, None, (0, 0, 0, 0), |surface, clip, dst, _| {
        for point in &mut points {
            (point.x, point.y) = dst.pt(point.x, point.y);
        }
        // A monochrome bitmap is a paletted one of black and white.
        let format = if surface.is_mono() { gradient::Format::Paletted } else { format };
        let mono = surface.is_mono();
        let area = clip.intersect_rect(&surface.bounds());
        for shape in indices.chunks_exact(mode.indices()) {
            let (v, bounds) = match mode {
                gradient::Mode::Triangle => {
                    let (v, bounds) = gradient::triangle_vertices([points[shape[0]], points[shape[1]], points[shape[2]]]);
                    (v.to_vec(), bounds)
                }
                _ => {
                    let (v, bounds) = gradient::rect_vertices(points[shape[0]], points[shape[1]], mode);
                    (v.to_vec(), bounds)
                }
            };
            drawn &= gradient::fill(&v, mode, bounds, &area, format, |x, y, value| {
                let colour = match format {
                    gradient::Format::Argb => value,
                    gradient::Format::Rgb555 => gradient::expand_555(value),
                    gradient::Format::Paletted if mono => [0, 0xFF_FFFF][nearest_index(&[0, 0xFF_FFFF], value)],
                    gradient::Format::Paletted => value,
                };
                surface.put(x, y, colour);
            });
        }
    });
    done && drawn
}

/// `ExtCreateRegion`'s region: the RGNDATA at `data` (`size` bytes long
/// by the caller's count), its rectangles moved through the XFORM at
/// `xform` if not 0. None (the call fails) without data, with a header
/// whose dwSize is under 32, or a size under the header's. Windows does
/// not look at iType or nRgnSize, nor check that nCount rectangles fit
/// in `size` (Wine's tests: a size one byte short of the one rectangle
/// still makes it); empty and upside-down rectangles add nothing. With
/// an XFORM each rectangle is the polygon of its four corners, each
/// `x' = x * eM11 + y * eM21 + eDx`, `y' = x * eM12 + y * eM22 + eDy`
/// rounded to nearest, filled as `CreatePolygonRgn` fills.
fn ext_create_region(memory: &mut dyn GuestMemory, xform: u32, size: u32, data: u32) -> Option<Region> {
    if data == 0 || size < 32 {
        return None;
    }
    let header = memory.read_bytes(data, 32)?;
    let word = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    if word(0) < 32 {
        return None;
    }
    let count = word(8).min(1 << 20) as usize;
    let bytes = memory.read_bytes(data + 32, count * 16)?;
    let transform = if xform != 0 {
        let raw = memory.read_bytes(xform, 24)?;
        let f = |i: usize| f32::from_le_bytes([raw[i * 4], raw[i * 4 + 1], raw[i * 4 + 2], raw[i * 4 + 3]]) as f64;
        Some([f(0), f(1), f(2), f(3), f(4), f(5)])
    } else {
        None
    };
    let mut region = Region::empty();
    for chunk in bytes.chunks_exact(16) {
        let v = |i: usize| i32::from_le_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        let rect = Rect::new(v(0), v(1), v(2), v(3));
        if rect.left >= rect.right || rect.top >= rect.bottom {
            continue;
        }
        let part = match transform {
            None => Region::from_rect(rect),
            Some([m11, m12, m21, m22, dx, dy]) => {
                let corners = [(rect.left, rect.top), (rect.right, rect.top), (rect.right, rect.bottom), (rect.left, rect.bottom)].map(|(x, y)| {
                    let (x, y) = (x as f64, y as f64);
                    ((x * m11 + y * m21 + dx + 0.5).floor() as i32, (x * m12 + y * m22 + dy + 0.5).floor() as i32)
                });
                Region::from_spans(&gfx::polygon_spans(&corners, true))
            }
        };
        region = region.union(&part);
    }
    Some(region.normalized())
}

/// How [`blit_dcs`] picks each pixel's operation.
#[derive(Clone, Copy)]
enum Select {
    All,
    Mask { bitmap: u32, x: i32, y: i32, background: u8 },
    Transparent(Rgb),
}

/// A `MaskBlt` or `PlgBlt` mask: the bitmap's pixels, when it is a
/// monochrome bitmap (anything else is an error).
fn mask_surface(memory: &mut dyn GuestMemory, ctx: &ApiContext, bitmap: u32) -> Option<Surface> {
    let mut shared = ctx.shared.borrow_mut();
    let is_dib = matches!(shared.gdi.objects.get(&bitmap), Some(GdiObject::Bitmap(Bitmap { dib: Some(_), .. })));
    if is_dib {
        sync_in(memory, &mut shared, bitmap);
    }
    let surface = shared.gdi.bitmap_surface(bitmap)?;
    surface.is_mono().then(|| surface.clone())
}

/// Run `draw` on the destination DC's surface (taken out of the shared
/// state, with its clip and drawing state) and, when `src_dc` is given,
/// the source DC's (and its drawing state); `src` is the logical source
/// rectangle, of which rows a DIB section source reads. DIB sections
/// are read before and written back after. False when a DC is missing.
fn with_two_surfaces(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    src_dc: Option<u32>,
    src: (i32, i32, i32, i32),
    draw: impl FnOnce(&mut Surface, &Region, &DrawCtx, Option<(&Surface, &DrawCtx)>),
) -> bool {
    let uses_source = src_dc.is_some();
    let src_dc = src_dc.unwrap_or(0);
    // A source that is a DIB section of its own: its rows read and decoded
    // first, without the lock (#212).
    let decoded = uses_source
        .then(|| {
            let shared = ctx.shared.borrow();
            let dst = resolve(&shared, hdc)?;
            let s = resolve(&shared, src_dc)?;
            let handle = s.dib.filter(|_| s.key != dst.key)?;
            let (_, sy) = s.ctx.pt(src.0, src.1);
            let (_, sh) = s.ctx.extent(src.0, src.1, src.2, src.3);
            let (top, bottom) = source_rows(sy, sh);
            Some((handle, top, bottom))
        })
        .flatten()
        .and_then(|(handle, top, bottom)| sync_in_rows_unlocked(ctx, memory, handle, top, bottom));
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    flatten_for_dc(shared, hdc, false);
    if uses_source {
        flatten_for_dc(shared, src_dc, true);
        read_screen(shared, src_dc, src, 2);
    }
    let before = draw_on_screen(shared, hdc);
    let Some(dst) = resolve(shared, hdc) else {
        return false;
    };
    let source_info = if uses_source { resolve(shared, src_dc) } else { None };
    if uses_source && source_info.is_none() {
        return false;
    }
    if let Some(handle) = dst.dib {
        sync_in(memory, shared, handle);
        track_drawing(shared, handle);
    }
    // Of a source that is another surface than the destination's, only
    // the rows the blit reads.
    if let Some(s) = source_info.as_ref() {
        if let Some(handle) = s.dib.filter(|_| s.key != dst.key) {
            let (_, sy) = s.ctx.pt(src.0, src.1);
            let (_, sh) = s.ctx.extent(src.0, src.1, src.2, src.3);
            let (top, bottom) = source_rows(sy, sh);
            let height = shared.gdi.bitmap_surface(handle).map_or(0, |s| s.height);
            let wanted = (handle, top.clamp(0, height), bottom.clamp(0, height));
            let done = decoded.as_ref().is_some_and(|rows| (rows.handle, rows.top, rows.bottom) == wanted && put_decoded_rows(shared, rows));
            if !done {
                sync_in_rows(memory, shared, handle, top, bottom);
            }
        } else if let Some(handle) = s.dib {
            sync_in(memory, shared, handle);
        }
    }
    let Some(mut surface) = take_surface(shared, dst.key) else {
        return false;
    };
    // Source surface: a copy when it is the destination surface, else
    // taken out for the blit and put back after it (a copy of a window's
    // backing store, 8 MB at 1080p, for each BitBlt: #176).
    let source_surface = source_info.as_ref().map(|s| {
        let (surface, taken) = if s.key == dst.key {
            (Some(surface.clone()), false)
        } else {
            let taken = take_surface(shared, s.key);
            let was = taken.is_some();
            (taken, was)
        };
        (surface.unwrap_or_else(|| Surface::new(0, 0, 24)), s, taken)
    });
    draw(&mut surface, &dst.clip, &dst.ctx, source_surface.as_ref().map(|(surface, info, _)| (surface, &info.ctx)));
    put_surface(shared, dst.key, surface);
    if let Some((source, info, true)) = source_surface {
        put_back_surface(shared, info.key, source);
    }
    drawn_on_screen(shared, before);
    if let Some(handle) = dst.dib {
        sync_out(memory, shared, handle);
    }
    true
}

/// `PlgBlt`: the source rectangle `src` (logical units of the source DC)
/// onto the parallelogram of `points` (logical units of the destination
/// DC), where the monochrome `mask` bitmap, if any, is 1.
fn plg_blt(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hdc: u32,
    points: [(i32, i32); 3],
    src_dc: u32,
    src: (i32, i32, i32, i32),
    mask: Option<(u32, i32, i32)>,
) -> bool {
    let mask_bits = match mask {
        Some((bitmap, x, y)) => match mask_surface(memory, ctx, bitmap) {
            Some(surface) => Some((surface, x, y)),
            None => return false,
        },
        None => None,
    };
    // A parallelogram whose corners are whole pixels of a rectangle on
    // the device is StretchBlt's, pixel for pixel (Windows, #1045: in
    // MM_TEXT, a mapping that flips, and from a mapped source alike).
    let device = {
        let shared = ctx.shared.borrow();
        resolve(&shared, hdc).map(|s| points.map(|(x, y)| s.ctx.pt_sixteenths(x, y)))
    };
    if let Some([a, b, c]) = device {
        let whole = |v: f64| (v * 16.0 + 0.5).floor() as i64 % 16 == 0;
        if mask.is_none() && a.1 == b.1 && a.0 == c.0 && [a.0, a.1, b.0, c.1].into_iter().all(whole) {
            let [p, q, r] = points;
            return blit_dcs(ctx, memory, hdc, (p.0, p.1, q.0 - p.0, r.1 - p.1), src_dc, src, 0xCC, Select::All, false);
        }
    }
    with_two_surfaces(ctx, memory, hdc, Some(src_dc), src, |surface, clip, dst, source| {
        let Some((source, info)) = source else { return };
        // (The points in sixteenths, the source's extents from its mapped
        // corners: Windows, #1035, #1045.)
        let corners = points.map(|(x, y)| dst.pt_sixteenths(x, y));
        let (sx, sy) = info.pt(src.0, src.1);
        let (sw, sh) = info.extent(src.0, src.1, src.2, src.3);
        let mask = mask_bits.as_ref().map(|(m, x, y)| (m, *x, *y));
        gfx::plg_blit(surface, clip, corners, source, (sx, sy, sw, sh), mask, dst.mono, info.mono.background);
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// #550: GetTextMetrics' tmAveCharWidth is each raster face's own
    /// average width (dfAvgWidth): 7 for the System font (its "x" is 8),
    /// 5, 7 and 8 for MS Sans Serif 8, 10 and 12.
    /// DrawText's hidden prefix in a shaped line (#853, #850): put back
    /// before the prefixed character, and the underline from its leading
    /// edge to the character's trailing one. Windows (run 50334625634,
    /// DejaVu Sans): "F&ile", F 0..12, the '&' 12..15 and i 15..19 of
    /// one cluster, is underlined 12..18 from the line's left; "s&alam",
    /// the '&' 29..24 and lam 24..19 of lam-alef's cluster, 20..29 (a
    /// right-to-left letter's cell a pixel to the right).
    #[test]
    fn a_prefix_is_put_back_and_underlined_by_its_edges() {
        let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(prefixed(&w("File"), Some(1)), (w("F&ile"), Some(vec![false, true, false, false, false])));
        assert_eq!(prefixed(&w("File"), None), (w("File"), None));
        assert_eq!(prefixed(&w("File"), Some(9)), (w("File"), None));
        let line = crate::win32::lpk::Line { edges: vec![(0, 12), (12, 15), (15, 19), (19, 25), (25, 39)], ..Default::default() };
        assert_eq!(prefix_underline(&line, &w("F&ile"), 1), Some((12, 7)));
        let text = w("\u{633}&\u{644}\u{627}\u{645}");
        let line = crate::win32::lpk::Line { edges: vec![(49, 29), (29, 24), (24, 19), (19, 15), (15, 0)], ..Default::default() };
        assert_eq!(prefix_underline(&line, &text, 1), Some((20, 10)));
        // A prefix that ends the line has no character to underline.
        assert_eq!(prefix_underline(&line, &text, 4), None);
    }

    #[test]
    fn get_text_metrics_gives_a_raster_fonts_own_average_width() {
        let metric = |font: &LogFont, index: usize| {
            let bytes = textmetric_bytes(font);
            i32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap())
        };
        for (face, height, weight, cell, average) in [
            (&b"System"[..], 16, 700, 16, 7),
            (b"MS Sans Serif", -11, 400, 13, 5),
            (b"MS Sans Serif", -13, 400, 16, 7),
            (b"MS Sans Serif", -16, 400, 20, 8),
        ] {
            let font = LogFont::named(face, height, weight);
            assert_eq!((metric(&font, 0), metric(&font, 5)), (cell, average), "{} {height}", String::from_utf8_lossy(face));
        }
    }

    #[test]
    fn the_tooltip_colours_are_windows_own_black_on_pale_yellow() {
        // Issue #469: ILSpy's Light theme fills its text view with WPF's
        // SystemColors.InfoColor (GetSysColor(COLOR_INFOBK)) and draws its
        // light-theme syntax colours on it; OTW's dark tooltip colour made
        // the view dark grey. Windows' defaults: InfoWindow 255 255 225,
        // InfoText 0 0 0.
        assert_eq!(sys_color(24), 0xFFFFE1, "COLOR_INFOBK");
        assert_eq!(sys_color(23), 0x000000, "COLOR_INFOTEXT");
    }

    #[test]
    fn what_is_behind_a_see_through_window_goes_in_before_it() {
        // Issue #288, the desktop's order: windows back to front, their GL
        // layers and the background where no window is left for the end.
        // A see-through popup must be blended over them, so they go in
        // first. A 6x1 screen: background 0x111111; a window at 0..4 whose
        // whole surface is covered by its layer (0x0000AA, deferred); a
        // glass popup at 2..6 whose surface is black (alpha 0).
        let mut background = Surface::new(6, 1, 24);
        background.pixels.fill(0x11_1111);
        let mut frame = Surface::new(6, 1, 24);
        frame.pixels.fill(0xDE_AD00); // last frame's
        let back = Rect::new(0, 0, 4, 1);
        let layer = LayerShot { pixels: std::sync::Arc::new(vec![0x0000_00AA; 4]), x: 0, y: 0, width: 4, height: 1, region: Region::from_rect(Rect::new(0, 0, 4, 1)), alpha: false, translucent: false };
        let drawn = vec![back];
        let mut layers = vec![(layer, 0, 0, drawn.len())];
        let popup = [Rect::new(2, 0, 6, 1)];
        put_behind(&mut frame, &background, &popup, &drawn, &drawn, &mut layers);
        assert!(layers.is_empty(), "drawn now, not again at the end");
        assert_eq!(frame.pixels, [0xAA, 0xAA, 0xAA, 0xAA, 0x11_1111, 0x11_1111]);
        // Then the popup is blended: what is behind shows through it.
        let mut surface = Surface::with_alpha(4, 1);
        surface.pixels = vec![0, 0, 0x8000_0000, 0xFF12_3456];
        let look = crate::win32::see_through::Look::Glass { client: surface.bounds(), inner: None, backdrop: None };
        crate::win32::see_through::blend_surface(&mut frame, &surface, 2, 0, &Region::from_rect(surface.bounds()), &look);
        // (Black glass at 2 and 3: the layer behind; 0x11 at 127/255 = 8.)
        assert_eq!(frame.pixels, [0xAA, 0xAA, 0xAA, 0xAA, 0x08_0808, 0x12_3456]);
    }

    #[test]
    fn a_big_frame_is_copied_in_bands_as_one_row_at_a_time_would() {
        // A 1080p frame is copied on several processors (#202): every row
        // in its place, offset and clipped as the small copy does.
        let (fw, fh) = (700, 500);
        let frame: Vec<u32> = (0..fw * fh).map(|i| 0xFF00_0000 | i as u32).collect();
        let mut surface = Surface::new(800, 600, 32);
        let clip = Region::from_rect(Rect::new(0, 0, 800, 590)).subtract_rect(&Rect::new(100, 100, 120, 105));
        copy_frame(&mut surface, &clip, 30, 20, fw, fh, &frame, false);
        for y in 0..600 {
            for x in 0..800 {
                let inside = (30..30 + fw).contains(&x) && (20..20 + fh).contains(&y) && y < 590 && !((100..120).contains(&x) && (100..105).contains(&y));
                let want = if inside { ((y - 20) * fw + (x - 30)) as u32 } else { 0 };
                assert_eq!(surface.pixels[(y * 800 + x) as usize], want, "({x}, {y})");
            }
        }
    }

    #[test]
    fn a_frame_is_copied_by_rows_inside_the_clip_without_alpha() {
        // SwapBuffers' frame (#164): 4x3 ARGB pixels to (1, 1) of a 6x5
        // surface, clipped to x < 4 and with a hole at (2, 2).
        let mut surface = Surface::new(6, 5, 32);
        surface.pixels.iter_mut().for_each(|p| *p = 0x0012_3456);
        let frame: Vec<u32> = (0..12).map(|i| 0xFF00_0000 | i).collect();
        let clip = Region::from_rect(Rect::new(0, 0, 4, 5)).subtract_rect(&Rect::new(2, 2, 3, 3));
        copy_frame(&mut surface, &clip, 1, 1, 4, 3, &frame, false);
        let at = |x: i32, y: i32| surface.pixels[(y * 6 + x) as usize];
        assert_eq!((at(1, 1), at(2, 1), at(3, 1)), (0, 1, 2), "the top row, alpha dropped");
        assert_eq!(at(4, 1), 0x0012_3456, "outside the clip");
        assert_eq!(at(2, 2), 0x0012_3456, "the hole");
        assert_eq!((at(1, 2), at(3, 2)), (4, 6));
        assert_eq!((at(1, 3), at(3, 3)), (8, 10));
        assert_eq!(at(0, 1), 0x0012_3456, "left of the frame");
        assert_eq!(at(1, 4), 0x0012_3456, "below the frame");
    }

    /// Memory that notes the longest read made of it.
    struct Reads(crate::win32::nt6::testing::Sparse, usize);
    impl GuestMemory for Reads {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.1 = self.1.max(len);
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.0.ptr_size()
        }
    }

    fn gdi(ctx: &ApiContext, memory: &mut Reads, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    }

    #[test]
    fn a_deleted_dib_sections_bits_go_back_to_the_heap() {
        // VLC's Qt makes a window-sized DIB section as its backing store
        // and deletes it when the video window changes, each time the clip
        // loops: their bits stayed in the heap until it was full and
        // CreateDIBSection failed (Qt's qFatal, "createDIB: CreateDIBSection
        // failed", at about the ninth loop).
        let ctx = ApiContext::default();
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
        let header: Vec<u8> = [40u32, 16, 8].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1000, &header);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bits_of = |memory: &mut Reads| memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
        let bits = bits_of(&mut memory);
        assert_eq!(ctx.shared.borrow().heap.size_of(bits), Some(16 * 8 * 4));
        assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
        assert_eq!(ctx.shared.borrow().heap.size_of(bits), None, "the bits are free");
        assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 0, "deleted once");
        // One still selected into a DC keeps its bits: the program may
        // still draw there through the DC.
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
        let bits = bits_of(&mut memory);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
        assert_eq!(gdi(&ctx, &mut memory, "DeleteObject", &[section]), 1);
        assert!(ctx.shared.borrow().heap.size_of(bits).is_some(), "selected: kept");
    }

    #[test]
    fn a_blit_from_a_dib_section_reads_only_the_rows_it_copies() {
        // Qt flushes a few rows of its window-sized backing store (a DIB
        // section) at a time: VLC's BitBlts read and decoded the whole
        // 1080p section, and copied it, each time, 5 ms under the
        // process's lock (#176). A 16x8 32-bit bottom-up section, rows 2
        // and 3 copied to (1, 1) of a bitmap.
        let ctx = ApiContext::default();
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
        // BITMAPINFOHEADER at 0x1000: 16x8 (bottom-up), 32 bpp, BI_RGB.
        let header: Vec<u8> = [40u32, 16, 8].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1000, &header);
        let source = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[source, 0x1000, 0, 0x2000, 0, 0]);
        assert_ne!(section, 0);
        gdi(&ctx, &mut memory, "SelectObject", &[source, section]);
        let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        // Each pixel says where it is (top-down row y, column x), with an
        // alpha byte that is not drawn.
        for y in 0..8u32 {
            let line = 7 - y;
            let row: Vec<u8> = (0..16u32).flat_map(|x| (0xAA00_0000 | y << 8 | x).to_le_bytes()).collect();
            memory.write_bytes(bits + line * 64, &row);
        }
        let target = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        // (Compatible with the section's DC: a colour bitmap.)
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[source, 8, 4]);
        gdi(&ctx, &mut memory, "SelectObject", &[target, bitmap]);
        gdi(&ctx, &mut memory, "PatBlt", &[target, 0, 0, 8, 4, 0x00FF_0062]);
        memory.1 = 0;
        assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 1, 1, 5, 2, source, 3, 2, 0x00CC_0020]), 1);
        assert!(memory.1 <= 2 * 64, "read {} bytes of the section for two rows", memory.1);
        let pixel = |memory: &mut Reads, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[target, x, y]);
        // (GetPixel gives COLORREF: 0x00BBGGRR.)
        assert_eq!(pixel(&mut memory, 1, 1), 0x0003_0200, "source (3, 2)");
        assert_eq!(pixel(&mut memory, 5, 2), 0x0007_0300, "source (7, 3)");
        assert_eq!(pixel(&mut memory, 0, 1), 0xFF_FFFF, "left of the copy");
        assert_eq!(pixel(&mut memory, 6, 1), 0xFF_FFFF, "right of it");
        assert_eq!(pixel(&mut memory, 1, 3), 0xFF_FFFF, "below it");
        // The section itself is still whole for what reads all of it.
        let whole = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let copy = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[source, 16, 8]);
        gdi(&ctx, &mut memory, "SelectObject", &[whole, copy]);
        gdi(&ctx, &mut memory, "BitBlt", &[whole, 0, 0, 16, 8, source, 0, 0, 0x00CC_0020]);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[whole, 15, 7]), 0x000F_0700);
    }

    #[test]
    fn get_pixel_of_a_dib_section_reads_its_row_and_writes_nothing() {
        // #937: GetPixel read and decoded the whole section, then encoded
        // it and wrote it back, for each pixel. It reads the pixel's row
        // of the program's bits now (what the program wrote there last),
        // and leaves the bits as they are. A 16x8 32-bit bottom-up
        // section whose pixels say where they are, with an alpha byte.
        let ctx = ApiContext::default();
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
        let header: Vec<u8> = [40u32, 16, 8].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1000, &header);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
        let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        for y in 0..8u32 {
            let row: Vec<u8> = (0..16u32).flat_map(|x| (0xAA00_0000 | y << 8 | x).to_le_bytes()).collect();
            memory.write_bytes(bits + (7 - y) * 64, &row);
        }
        let before = memory.read_bytes(bits, 16 * 8 * 4).unwrap();
        memory.1 = 0;
        // (GetPixel gives COLORREF: 0x00BBGGRR.)
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 3, 2]), 0x0003_0200);
        assert!(memory.1 <= 64, "read {} bytes of the section for a pixel", memory.1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 15, 7]), 0x000F_0700);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 16, 7]), u32::MAX, "outside");
        assert_eq!(memory.read_bytes(bits, 16 * 8 * 4).unwrap(), before, "the bits as they were, alpha too");
        // What the program writes into its bits is what the next one reads.
        memory.write_bytes(bits + 5 * 64 + 4 * 4, &0x0012_3456u32.to_le_bytes());
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 4, 2]), 0x0056_3412);
        // And a drawing call still finds the whole section as the program
        // left it (only GetPixel's row was read into its surface).
        let copy = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[dc, 16, 8]);
        gdi(&ctx, &mut memory, "SelectObject", &[copy, bitmap]);
        memory.write_bytes(bits, &0x0065_4321u32.to_le_bytes());
        gdi(&ctx, &mut memory, "BitBlt", &[copy, 0, 0, 16, 8, dc, 0, 0, 0x00CC_0020]);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[copy, 0, 7]), 0x0021_4365, "bottom row, written last");
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[copy, 4, 2]), 0x0056_3412);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[copy, 9, 6]), 0x0009_0600);
    }

    #[test]
    fn the_tests_pixels_are_what_get_pixel_gives() {
        // `pixels` (#937) reads a DC's picture at once: what GetPixel gives
        // at each pixel, a mirrored DC's and one with a clip region too.
        let ctx = ApiContext::default();
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let header: Vec<u8> = [40u32, 12, 6].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1000, &header);
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x2000, 0, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
        let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        let picture: Vec<u8> = (0..72u32).flat_map(|i| (i * 0x0003_0507).to_le_bytes()).collect();
        memory.write_bytes(bits, &picture);
        let each = |memory: &mut Reads| (0..8).flat_map(|y| (0..14).map(move |x| (x, y))).map(|(x, y)| gdi(&ctx, memory, "GetPixel", &[dc, x, y])).collect::<Vec<u32>>();
        let plain = each(&mut memory);
        assert_eq!(pixels(&ctx, &mut memory, dc, 14, 8), plain);
        assert!(plain.contains(&u32::MAX) && plain.iter().any(|&p| p != u32::MAX));
        gdi(&ctx, &mut memory, "SetLayout", &[dc, 1]);
        let mirrored = each(&mut memory);
        assert_ne!(mirrored, plain);
        assert_eq!(pixels(&ctx, &mut memory, dc, 14, 8), mirrored);
        gdi(&ctx, &mut memory, "SetLayout", &[dc, 0]);
        gdi(&ctx, &mut memory, "IntersectClipRect", &[dc, 2, 1, 7, 4]);
        let clipped = each(&mut memory);
        assert_ne!(clipped, plain);
        assert_eq!(pixels(&ctx, &mut memory, dc, 14, 8), clipped);
    }

    /// Memory that can be read without the process's lock (as the
    /// bare-metal kernel's: `read_bytes_unlocked`), or not (`unlocked`
    /// false): notes, for each big read, whether it was made so and
    /// whether the process's lock was held.
    struct Unlocked {
        memory: crate::win32::nt6::testing::Sparse,
        unlocked: bool,
        big_reads: Vec<(&'static str, bool)>,
    }

    impl GuestMemory for Unlocked {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            if len >= 4096 {
                self.big_reads.push(("locked", crate::kernel::lock::holding()));
            }
            self.memory.read_bytes(va, len)
        }
        fn read_bytes_unlocked(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            if !self.unlocked {
                return None;
            }
            self.big_reads.push(("unlocked", crate::kernel::lock::holding()));
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
    }

    /// A 256x80 32-bit bottom-up DIB section whose pixels say where they
    /// are (row << 12 | column, with an alpha byte), blitted (rows 4..68,
    /// all of each) to a bitmap of a DC of its own as Qt flushes its
    /// backing store, with the process's lock held: each big read of the
    /// program's memory, whether the lock was given up, and the bitmap's
    /// pixels.
    fn blit_big_section(unlocked: bool) -> (Vec<(&'static str, bool)>, Vec<bool>, Vec<u32>) {
        let ctx = ApiContext::default();
        let mut memory = Unlocked { memory: crate::win32::nt6::testing::Sparse::new(8), unlocked, big_reads: Vec::new() };
        let call = |memory: &mut Unlocked, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        let (w, h) = (256u32, 80u32);
        let header: Vec<u8> = [40u32, w, h].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1000, &header);
        let source = call(&mut memory, "CreateCompatibleDC", &[0]);
        let section = call(&mut memory, "CreateDIBSection", &[source, 0x1000, 0, 0x2000, 0, 0]);
        call(&mut memory, "SelectObject", &[source, section]);
        let bits = memory.read_bytes(0x2000, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        for y in 0..h {
            let row: Vec<u8> = (0..w).flat_map(|x| (0xAA00_0000 | y << 12 | x).to_le_bytes()).collect();
            memory.write_bytes(bits + (h - 1 - y) * w * 4, &row);
        }
        let target = call(&mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = call(&mut memory, "CreateCompatibleBitmap", &[source, w, 64]);
        call(&mut memory, "SelectObject", &[target, bitmap]);
        memory.big_reads.clear();
        crate::win32::slow::take_released();
        let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "BitBlt");
        assert_eq!(call(&mut memory, "BitBlt", &[target, 0, 0, w, 64, source, 0, 4, 0x00CC_0020]), 1);
        let released = crate::win32::slow::take_released();
        let pixels = ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().pixels.clone();
        (memory.big_reads, released, pixels)
    }

    #[test]
    fn a_blit_reads_and_decodes_its_source_rows_without_the_process_lock() {
        // Qt's BitBlt of its 1080p backing store held vlc.exe's lock 1.4
        // ms a call, reading and decoding the rows (#212): now they are
        // read through `read_bytes_unlocked` with the lock given up, and
        // only put in place with it.
        let (reads, released, pixels) = blit_big_section(true);
        assert_eq!(reads, [("unlocked", false)], "one read of the rows, without the lock");
        assert_eq!(released, [true], "the lock given up once");
        for (y, x) in [(0u32, 0u32), (0, 255), (31, 100), (63, 0), (63, 255)] {
            // (The compatible bitmap is the display's 32 bits: it keeps
            // the alpha, #268.)
            assert_eq!(pixels[(y * 256 + x) as usize], 0xAA00_0000 | (y + 4) << 12 | x, "({x}, {y}): source row {}", y + 4);
        }
    }

    #[test]
    fn source_rows_that_cannot_be_read_without_the_lock_are_read_with_it() {
        // The hosted runner (no `read_bytes_unlocked`): the same picture,
        // read with the lock.
        let (reads, _, pixels) = blit_big_section(false);
        assert_eq!(reads, [("locked", true)]);
        assert_eq!(pixels, blit_big_section(true).2);
    }

    #[test]
    fn decoded_rows_are_not_put_into_a_section_that_changed_meanwhile() {
        // Another thread may delete or replace the section while the rows
        // are decoded without the lock: then they are read again with it.
        let mut shared = SharedState::default();
        let section = DibSection { bits: 0x5000, width: 4, height: 2, bpp: 32, colors: Vec::new(), masks: None };
        let handle = shared.gdi.insert(GdiObject::Bitmap(Bitmap { surface: Surface::new(4, 2, 32), dib: Some(section) }));
        let rows = DecodedRows { handle, bits: 0x5000, top: 1, bottom: 2, pixels: vec![7; 4] };
        assert!(put_decoded_rows(&mut shared, &rows));
        assert_eq!(shared.gdi.bitmap_surface(handle).unwrap().pixels, [0, 0, 0, 0, 7, 7, 7, 7]);
        assert!(!put_decoded_rows(&mut shared, &DecodedRows { bits: 0x6000, ..rows }), "other bits");
        let rows = DecodedRows { handle, bits: 0x5000, top: 0, bottom: 2, pixels: vec![9; 4] };
        assert!(!put_decoded_rows(&mut shared, &rows), "rows of another size");
        shared.gdi.objects.remove(&handle);
        assert!(!put_decoded_rows(&mut shared, &DecodedRows { handle, bits: 0x5000, top: 0, bottom: 1, pixels: vec![1; 4] }), "gone");
    }

    #[test]
    fn plain_rows_decode_as_pixel_by_pixel_would() {
        // 24- and 32-bit rows go straight into the surface's rows (#212):
        // bottom-up and top-down, the alpha byte dropped, a surface
        // narrower than the rows cut, rows below it skipped.
        for bpp in [24u16, 32] {
            for height in [3i32, -3] {
                let info = DibInfo { width: 5, height, bpp, compression: 0, size_image: 0, header_size: 40, colors: Vec::new(), color_count: 0, masks: None, table_va: 0 };
                let stride = info.stride();
                let bits: Vec<u8> = (0..stride * 3).map(|i| (i * 7 + 1) as u8).collect();
                let mut fast = Surface::new(4, 2, 32);
                decode_dib(&info, &bits, &mut fast, 0, 3);
                let mut want = Surface::new(4, 2, 32);
                for line in 0..3usize {
                    let y = if height > 0 { 2 - line } else { line } as i32;
                    for x in 0..5usize {
                        let p = &bits[line * stride + x * (bpp as usize / 8)..];
                        want.put(x as i32, y, u32::from_le_bytes([p[0], p[1], p[2], 0]));
                    }
                }
                assert_eq!(fast.pixels, want.pixels, "{bpp} bpp, height {height}");
            }
        }
    }

    /// A 1100x800 top-level window with a 1024x768 GL child at (20, 10),
    /// and a DC of the child.
    fn gl_window(ctx: &ApiContext) -> (u32, u32, u32) {
        let (top, child) = (0x1_0010, 0x1_0020);
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: top, width: 1100, height: 800, style: 0x8000_0000, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: top, x: 20, y: 10, width: 1024, height: 768, style: 0x4000_0000, visible: true, ..Default::default() });
        crate::win32::user::ensure_surface(&mut shared, top);
        let dc = shared.gdi.new_dc(DcTarget::Window { hwnd: child, client: true, paint: None });
        (top, child, dc)
    }

    #[test]
    fn a_big_gl_frame_is_a_layer_copied_without_the_process_lock() {
        // SwapBuffers of VLC's 1080p frame copied 8 MB into the window's
        // surface with vlc.exe's lock held (#214): now into a buffer of
        // the window's layer, with the lock given up, and the desktop
        // draws the layer over the surface.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (top, _, dc) = gl_window(&ctx);
        let (w, h) = (1024, 768);
        let frame: Vec<u32> = (0..w * h).map(|i| 0xFF00_0000 | i as u32).collect();
        let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "SwapBuffers");
        crate::win32::slow::take_released();
        assert_eq!(present_layer(&ctx, &mut memory, dc, w, h, &frame), Some(true));
        assert_eq!(crate::win32::slow::take_released(), [true], "copied with the lock given up");
        let background = sys_color(15);
        {
            let shared = ctx.shared.borrow();
            let layer = shown_layer(&shared, top).expect("a layer");
            assert_eq!((layer.x, layer.y, layer.width, layer.height), (20, 10, w, h));
            assert_eq!(layer.front[5], 5, "its pixels, the alpha byte dropped");
            assert_eq!(shared.gdi.surfaces[&top].pixels[10 * 1100 + 25], background, "the surface is not drawn on");
        }
        // The next frame takes the buffer the frame before last was in.
        let first = ctx.shared.borrow().gdi.layers[&top].front.as_ptr();
        let second: Vec<u32> = vec![0x00AB_CDEF; (w * h) as usize];
        present_layer(&ctx, &mut memory, dc, w, h, &second);
        let third: Vec<u32> = vec![0x0012_3456; (w * h) as usize];
        present_layer(&ctx, &mut memory, dc, w, h, &third);
        assert_eq!(ctx.shared.borrow().gdi.layers[&top].front.as_ptr(), first, "two buffers, taken in turn");
        // The screen as the desktop draws it: the layer over the surface,
        // inside the window.
        let mut screen = Surface::new(1200, 900, 32);
        {
            let shared = ctx.shared.borrow();
            let surface = &shared.gdi.surfaces[&top];
            shown_layer(&shared, top).unwrap().draw_on(&mut screen, 50, 60, surface.bounds());
        }
        assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 20], 0x12_3456, "the layer's top left");
        assert_eq!(screen.pixels[(60 + 9) * 1200 + 50 + 20], 0, "above it, nothing");
        // A call reading the window's pixels (GetPixel on its DC) puts the
        // layer into the surface first.
        assert_eq!(dispatch(&ctx, &mut memory, &ImportName::ByName("GetPixel".into()), &[dc, 3, 4]).map(|o| o.value), Some(0x56_3412), "COLORREF of 0x123456");
        assert!(ctx.shared.borrow().gdi.layers.is_empty(), "flattened");
        assert_eq!(ctx.shared.borrow().gdi.surfaces[&top].pixels[14 * 1100 + 23], 0x12_3456);
    }

    #[test]
    fn the_desktop_composes_a_layered_window_and_draws_the_layer_without_the_lock() {
        // The desktop drew VLC's 8 MB GL layer over the window's surface
        // with vlc.exe's lock held, 30 times a second: 214 ms of each 5 s
        // (#219). With the lock it now copies only the surface around the
        // layer, and keeps the layer's frame (shared, not copied) to draw
        // after it gives the lock back.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (top, _, dc) = gl_window(&ctx);
        let (w, h) = (1024, 768);
        present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
        ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x00AA_AAAA);
        let mut screen = Surface::new(1200, 900, 32);
        screen.pixels.fill(0x0055_5555);
        let shot = compose_window(&ctx.shared.borrow(), top, &mut screen, 50, 60, true).expect("the layer, to draw later");
        assert_eq!(screen.pixels[60 * 1200 + 50], 0xAA_AAAA, "the surface around the layer");
        assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 19], 0xAA_AAAA, "left of it");
        assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 20], 0x55_5555, "under the layer the surface is not copied");
        assert_eq!(screen.pixels[(60 + 10 + 767) * 1200 + 50 + 20 + 1023], 0x55_5555);
        assert_eq!(screen.pixels[(60 + 10 + 768) * 1200 + 50 + 20], 0xAA_AAAA, "below it");
        // The program presents the next frames meanwhile: the shot keeps
        // its own, and the program another buffer.
        present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0044_4444; (w * h) as usize]).unwrap();
        present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0066_6666; (w * h) as usize]).unwrap();
        assert_eq!(ctx.shared.borrow().gdi.layers[&top].front[0], 0x66_6666);
        // Drawn with no lock, under a window in front of it.
        let front = Region::from_rect(Rect::new(100, 100, 200, 200));
        shot.draw_on(&mut screen, 50, 60, &front);
        assert_eq!(screen.pixels[(60 + 10) * 1200 + 50 + 20], 0x11_2233, "the frame it was taken with");
        assert_eq!(screen.pixels[150 * 1200 + 150], 0x55_5555, "not over the window in front");
        assert_eq!(screen.pixels[(60 + 10 + 767) * 1200 + 50 + 20 + 1023], 0x11_2233);
        // The same picture as the layer drawn over the whole surface.
        let mut whole = Surface::new(1200, 900, 32);
        whole.pixels.fill(0x0055_5555);
        compose_window(&ctx.shared.borrow(), top, &mut whole, 50, 60, false);
        let mut composed = Surface::new(1200, 900, 32);
        composed.pixels.fill(0x0055_5555);
        compose_window(&ctx.shared.borrow(), top, &mut composed, 50, 60, true).unwrap().draw_on(&mut composed, 50, 60, &Region::empty());
        assert_eq!(whole.pixels, composed.pixels);
        assert_eq!(whole.pixels[(60 + 10) * 1200 + 50 + 20], 0x66_6666, "with_layer false: drawn there and then");
    }

    /// #870: what a window shows at a point is its layer's pixel where a
    /// layer shows (VLC's video is a GL layer over its window's surface,
    /// which has nothing of it), else its surface's: Alt+Tab's picture of
    /// the window is made of that.
    #[test]
    fn what_a_window_shows_at_a_point_is_its_layers_where_one_shows() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (top, _, dc) = gl_window(&ctx);
        ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0xFF12_3456);
        let at = |x: i32, y: i32| {
            let shared = ctx.shared.borrow();
            shoot_window(&shared, top).unwrap().pixel(x, y, shared.gdi.surfaces[&top].pixels[(y * 1100 + x) as usize])
        };
        // No layer: the surface's, its top byte dropped.
        assert_eq!(at(30, 20), 0x12_3456);
        // A frame 1024 by 768 at (20, 10): its pixels there, the
        // surface's around it.
        let (w, h) = (1024, 768);
        let frame: Vec<u32> = (0..w * h).map(|i| 0xFF00_0000 | i as u32).collect();
        present_layer(&ctx, &mut memory, dc, w, h, &frame).unwrap();
        assert_eq!(at(20, 10), 0);
        assert_eq!(at(25, 12), (2 * w + 5) as u32);
        assert_eq!(at(20 + w - 1, 10 + h - 1), (w * h - 1) as u32);
        assert_eq!((at(19, 10), at(20, 9), at(20 + w, 10), at(20, 10 + h)), (0x12_3456, 0x12_3456, 0x12_3456, 0x12_3456));
        // A layer that is not opaque is over the surface: half of each.
        let shot = LayerShot { pixels: std::sync::Arc::new(vec![0x8080_0000; 4]), x: 0, y: 0, width: 2, height: 2, region: Region::from_rect(Rect::new(0, 0, 2, 1)), alpha: true, translucent: true };
        assert_eq!(shot.over(1, 0, 0x0000_00FF), 0x80_007F);
        assert_eq!(shot.over(1, 1, 0xFF00_00FF), 0x00_00FF, "outside where it shows");
    }

    /// #919: a read from the screen DC (GetDC(0), CreateDC("DISPLAY"))
    /// gives the screen as shown: BitBlt, StretchBlt and GetPixel read a
    /// window's pixels where it is on the screen and the desktop around
    /// it, and what the window draws later is read by the next call.
    #[test]
    fn a_blit_from_the_screen_dc_reads_the_windows_as_shown() {
        let ctx = ApiContext::default();
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
        let top = 0x1_0010;
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (320, 200);
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: top, x: 30, y: 40, width: 100, height: 50, style: 0x8000_0000, visible: true, ..Default::default() });
            crate::win32::user::ensure_surface(&mut shared, top);
            let surface = shared.gdi.surfaces.get_mut(&top).unwrap();
            surface.pixels.fill(0x0012_3456);
            surface.pixels[0] = 0x00FF_0000;
        }
        let screen = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
        let pixel = |memory: &mut Reads, dc: u32, x: i32, y: i32| gdi(&ctx, memory, "GetPixel", &[dc, x as u32, y as u32]);
        // (GetPixel gives COLORREF: 0x00BBGGRR.)
        assert_eq!(pixel(&mut memory, screen, 30, 40), 0x0000_00FF, "the window's top left");
        assert_eq!(pixel(&mut memory, screen, 129, 89), 0x0056_3412, "its bottom right");
        assert_eq!(pixel(&mut memory, screen, 29, 40), 0x0080_8000, "the desktop left of it");
        assert_eq!(pixel(&mut memory, screen, 130, 90), 0x0080_8000);
        assert_eq!(pixel(&mut memory, screen, 319, 199), 0x0080_8000, "the screen's last pixel");
        assert_eq!(pixel(&mut memory, screen, 320, 199), u32::MAX, "outside the screen");

        // A screenshot: the whole screen into a bitmap.
        let target = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 320, 200]);
        gdi(&ctx, &mut memory, "SelectObject", &[target, bitmap]);
        assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 0, 0, 320, 200, screen, 0, 0, 0x00CC_0020]), 1);
        assert_eq!(pixel(&mut memory, target, 30, 40), 0x0000_00FF);
        assert_eq!(pixel(&mut memory, target, 31, 40), 0x0056_3412);
        assert_eq!(pixel(&mut memory, target, 29, 39), 0x0080_8000);
        assert_eq!(pixel(&mut memory, target, 130, 40), 0x0080_8000);

        // The window draws, and moves: the next read shows it.
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x0000_FF00);
            shared.gui.window_mut(top).unwrap().x = 200;
        }
        // A part of the screen, to twice its size (a magnifier).
        assert_eq!(gdi(&ctx, &mut memory, "StretchBlt", &[target, 0, 0, 20, 20, screen, 195, 40, 10, 10, 0x00CC_0020]), 1);
        assert_eq!(pixel(&mut memory, target, 9, 0), 0x0080_8000, "screen (199, 40): the desktop");
        assert_eq!(pixel(&mut memory, target, 10, 0), 0x0000_FF00, "screen (200, 40): the window");
        assert_eq!(pixel(&mut memory, target, 19, 19), 0x0000_FF00);
        assert_eq!(pixel(&mut memory, target, 30, 40), 0x0000_00FF, "the rest of the bitmap as it was");
    }

    /// #919: where a desktop composes the screen (bare metal), the screen
    /// DC reads what it shows: every program's windows, not only this
    /// one's.
    #[test]
    fn the_screen_dc_reads_what_the_host_shows() {
        fn shown(surface: &mut Surface, rows: core::ops::Range<i32>) {
            if surface.width != 64 {
                *surface = Surface::new(64, 48, 24);
            }
            for y in rows.start.max(0)..rows.end.min(48) {
                surface.pixels[y as usize * 64..][..64].fill(0x00AB_CDEF);
            }
            if rows.contains(&47) {
                surface.pixels[47 * 64 + 63] = 0x0001_0203;
            }
        }
        let ctx = ApiContext::default();
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(4), 0);
        ctx.shared.borrow_mut().gdi.shown = Some(shown);
        let screen = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
        let target = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 64, 48]);
        gdi(&ctx, &mut memory, "SelectObject", &[target, bitmap]);
        assert_eq!(gdi(&ctx, &mut memory, "BitBlt", &[target, 0, 0, 64, 48, screen, 0, 0, 0x00CC_0020]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 0, 0]), 0x00EF_CDAB);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[target, 63, 47]), 0x0003_0201);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 63, 47]), 0x0003_0201);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 64, 47]), u32::MAX, "outside the screen");
        // GetPixel asks the host for the row it reads only.
        let screen = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Screen);
        ctx.shared.borrow_mut().gdi.screen.pixels.fill(0);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[screen, 5, 7]), 0x00EF_CDAB);
        let shared = ctx.shared.borrow();
        let surface = &shared.gdi.screen;
        assert_eq!((surface.pixels[6 * 64 + 5], surface.pixels[7 * 64 + 5], surface.pixels[8 * 64 + 5]), (0, 0x00AB_CDEF, 0));
    }

    #[test]
    fn a_window_without_a_layer_is_copied_whole_and_clipped_to_the_screen() {
        let ctx = ApiContext::default();
        let (top, _, _) = gl_window(&ctx);
        ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x0012_3456);
        let mut screen = Surface::new(1000, 700, 32);
        assert!(compose_window(&ctx.shared.borrow(), top, &mut screen, -10, 5, true).is_none());
        assert_eq!(screen.pixels[5 * 1000], 0x12_3456);
        assert_eq!(screen.pixels[4 * 1000], 0, "above the window");
        assert_eq!(screen.pixels[699 * 1000 + 999], 0x12_3456, "to the screen's edge");
        assert!(compose_window(&ctx.shared.borrow(), 0x9999, &mut screen, 0, 0, true).is_none(), "no surface: nothing");
    }

    /// #563: a program whose lock the desktop could not have keeps the
    /// copies of its windows through the frame's sweep; another's that
    /// were not updated go.
    #[test]
    fn the_copies_of_a_busy_program_are_kept_through_a_sweep() {
        let mut copies = SurfaceCopies::default();
        let surface = Surface::new(8, 8, 24);
        let all = Region::from_rect(surface.bounds());
        assert!(copies.update(1, 0x10, 1, 0, &surface, &all));
        assert!(copies.update(2, 0x20, 1, 0, &surface, &all));
        copies.sweep();
        // The next frame: program 1 busy (kept), program 2 gone.
        copies.keep(1);
        copies.sweep();
        assert!(copies.get(1, 0x10).is_some(), "kept as it was");
        assert!(copies.get(2, 0x20).is_none(), "not drawn: forgotten");
        copies.sweep();
        assert!(copies.get(1, 0x10).is_none(), "kept for one sweep only");
    }

    #[test]
    fn the_desktop_copies_a_window_surface_again_only_once_it_changed() {
        // #277: the desktop copied VLC's window surface into every frame
        // with vlc.exe's lock held, though only the video's layer over it
        // changed. It now keeps a copy of what the frame shows of it,
        // made again only once the program drew on its windows, and
        // composes from it without the lock.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (top, child, gl_dc) = gl_window(&ctx);
        let top_dc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Window { hwnd: top, client: true, paint: None });
        let (w, h) = (1024, 768);
        let mut copies = SurfaceCopies::default();
        let update_with = |copies: &mut SurfaceCopies, now: u64, with_layer: bool| {
            let shared = ctx.shared.borrow();
            let surface = &shared.gdi.surfaces[&top];
            let reads = shoot_window(&shared, top).unwrap().reads(surface.bounds(), with_layer);
            copies.update(7, top, shared.gui.drawn(), now, surface, &reads)
        };
        let update = |copies: &mut SurfaceCopies, now: u64| update_with(copies, now, true);
        assert!(update(&mut copies, 0), "the first frame copies it");
        assert!(!update(&mut copies, 1_000), "unchanged: kept");
        assert_eq!(copies.take_counts(), (1, 1));
        let background = sys_color(15);
        assert_eq!(copies.get(7, top).unwrap().pixels[15 * 1100 + 25], background, "no layer yet: all of it");
        // GL frames and another process's frames are layers: the desktop
        // draws again, the surface is not copied again.
        let drawn = ctx.shared.borrow().gui.drawn();
        ctx.shared.borrow().gui.take_dirty();
        present_layer(&ctx, &mut memory, gl_dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
        assert!(ctx.shared.borrow().gui.take_dirty(), "a new frame to show");
        {
            let mut shared = ctx.shared.borrow_mut();
            show_hosted(&mut shared, top, child, 0x9_0000, 0, 0, Region::from_rect(Rect::new(0, 0, 2, 2)), 2, 2, &[0x00FF_0000; 4], false);
            assert!(shared.gui.take_dirty());
            assert_eq!(shared.gui.drawn(), drawn, "the surface did not change");
            // (Back to the GL frame for the rest.)
            shared.gdi.layers.clear();
        }
        present_layer(&ctx, &mut memory, gl_dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
        assert!(!update(&mut copies, 2_000));
        // Drawing on the window: copied again, with what was drawn, but
        // not under the layer, which the frame does not show.
        ctx.shared.borrow_mut().gdi.surfaces.get_mut(&top).unwrap().pixels[15 * 1100 + 25] = 0x00AB_CDEF;
        assert_eq!(dispatch(&ctx, &mut memory, &ImportName::ByName("PatBlt".into()), &[top_dc, 0, 0, 4, 4, 0x0000_0042]).map(|o| o.value), Some(1), "BLACKNESS");
        assert_ne!(ctx.shared.borrow().gui.drawn(), drawn);
        assert_eq!(copies.get(7, top).unwrap().pixels[0], background, "the copy as it was");
        assert!(update(&mut copies, 3_000));
        assert_eq!(copies.get(7, top).unwrap().pixels[0], 0, "drawn");
        assert_eq!(copies.get(7, top).unwrap().pixels[15 * 1100 + 25], background, "under the layer: not copied");
        // A window washed out as not responding shows its surface under
        // the layer: that part is copied then, the program's count the same.
        assert!(update_with(&mut copies, 3_000, false));
        assert_eq!(copies.get(7, top).unwrap().pixels[15 * 1100 + 25], 0xAB_CDEF);
        assert!(!update_with(&mut copies, 3_000, false));
        assert!(!update(&mut copies, 3_000), "less than the copy has");
        // Composed from the copy without the lock: as with the lock.
        let mut with_lock = Surface::new(1200, 900, 32);
        let mut from_copy = Surface::new(1200, 900, 32);
        let layer = compose_window(&ctx.shared.borrow(), top, &mut with_lock, 50, 60, true).unwrap();
        layer.draw_on(&mut with_lock, 50, 60, &Region::empty());
        let shot = shoot_window(&ctx.shared.borrow(), top).unwrap();
        assert!(!shot.shows_behind());
        let layer = shot.compose(copies.get(7, top).unwrap(), &mut from_copy, 50, 60, true).expect("its layer, to draw later");
        layer.draw_on(&mut from_copy, 50, 60, &Region::empty());
        assert!(with_lock.pixels == from_copy.pixels);
        assert_eq!(from_copy.pixels[60 * 1200 + 50], 0, "the surface's pixels");
        assert_eq!(from_copy.pixels[(60 + 10) * 1200 + 50 + 20], 0x11_2233, "the layer's");
        // Reading the GL window's pixels puts the layer into the surface:
        // that is drawing on it.
        let drawn = ctx.shared.borrow().gui.drawn();
        dispatch(&ctx, &mut memory, &ImportName::ByName("GetPixel".into()), &[gl_dc, 0, 0]);
        assert!(ctx.shared.borrow().gdi.layers.is_empty());
        assert_ne!(ctx.shared.borrow().gui.drawn(), drawn);
        assert!(update(&mut copies, 4_000));
        // A copy is made again after a second whatever the program says,
        // and for a surface of another size or format.
        assert!(!update(&mut copies, 4_000 + SURFACE_COPY_US - 1));
        assert!(update(&mut copies, 4_000 + SURFACE_COPY_US));
        let drawn = ctx.shared.borrow().gui.drawn();
        let all = Region::from_rect(Rect::new(0, 0, 10, 10));
        let mut small = Surface::new(10, 10, 24);
        small.pixels.fill(0x0012_3456);
        assert!(copies.update(7, top, drawn, 4_000 + SURFACE_COPY_US, &small, &all));
        assert_eq!((copies.get(7, top).unwrap().width, copies.get(7, top).unwrap().pixels[99]), (10, 0x12_3456));
        assert!(copies.update(7, top, drawn, 4_000 + SURFACE_COPY_US, &Surface::with_alpha(10, 10), &all));
        assert!(copies.get(7, top).unwrap().alpha);
        // A window not composed in a frame (gone, hidden) is forgotten.
        copies.sweep();
        assert!(copies.get(7, top).is_some());
        copies.sweep();
        assert!(copies.get(7, top).is_none());
    }

    #[test]
    fn a_shaped_window_with_a_gl_layer_shows_the_desktop_outside_its_region() {
        // SetWindowRgn (#259): the surface copied under the lock and the
        // layer drawn after it both stop at the window region.
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (top, _, dc) = gl_window(&ctx);
        let (w, h) = (1024, 768);
        present_layer(&ctx, &mut memory, dc, w, h, &vec![0x0011_2233; (w * h) as usize]).unwrap();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gdi.surfaces.get_mut(&top).unwrap().pixels.fill(0x00AA_AAAA);
            // A region over the surface's top left and part of the layer.
            let shape = Region::from_rect(Rect::new(0, 0, 500, 400));
            shared.gui.window_mut(top).unwrap().region = Some(shape);
        }
        let desktop = 0x0055_5555;
        for with_layer in [true, false] {
            let mut screen = Surface::new(1200, 900, 32);
            screen.pixels.fill(desktop);
            if let Some(shot) = compose_window(&ctx.shared.borrow(), top, &mut screen, 50, 60, with_layer) {
                shot.draw_on(&mut screen, 50, 60, &Region::empty());
            }
            let at = |x: i32, y: i32| screen.pixels[((60 + y) * 1200 + 50 + x) as usize];
            assert_eq!(at(0, 0), 0xAA_AAAA, "the surface inside the region");
            assert_eq!(at(20, 10), 0x11_2233, "the layer inside the region");
            assert_eq!(at(499, 399), 0x11_2233);
            assert_eq!(at(500, 10), desktop, "the layer stops at the region ({with_layer})");
            assert_eq!(at(20, 400), desktop, "below it too");
            assert_eq!(at(1099, 0), desktop, "the surface stops at it");
            assert_eq!(at(0, 799), desktop);
        }
    }

    #[test]
    fn a_small_gl_frame_is_drawn_into_the_surface_and_a_gone_windows_layer_goes() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let (top, child, dc) = gl_window(&ctx);
        assert_eq!(present_layer(&ctx, &mut memory, dc, 640, 480, &vec![0; 640 * 480]), None, "for draw_frame");
        present_layer(&ctx, &mut memory, dc, 1024, 768, &vec![0; 1024 * 768]).unwrap();
        // Hidden: not shown; destroyed: gone.
        ctx.shared.borrow_mut().gui.window_mut(child).unwrap().visible = false;
        assert!(shown_layer(&ctx.shared.borrow(), top).is_none());
        crate::win32::user::testing_destroy_window_record(&ctx, child);
        assert!(ctx.shared.borrow().gdi.layers.is_empty());
    }

    #[test]
    fn dib_round_trip_24bpp() {
        let info = DibInfo {
            width: 3,
            height: 2,
            bpp: 24,
            compression: 0,
            size_image: 0,
            header_size: 40,
            colors: Vec::new(),
            color_count: 0,
            masks: None,
            table_va: 0,
        };
        let mut surface = Surface::new(3, 2, 24);
        surface.put(0, 0, 0x112233);
        surface.put(2, 1, 0xABCDEF);
        let bits = encode_dib(&info, &surface, 0, 2);
        assert_eq!(bits.len(), 24);
        let mut decoded = Surface::new(3, 2, 24);
        decode_dib(&info, &bits, &mut decoded, 0, 2);
        assert_eq!(decoded.get(0, 0), Some(0x112233));
        assert_eq!(decoded.get(2, 1), Some(0xABCDEF));
    }

    /// A 2x2 24-bit .bmp file, bottom-up: red, green / blue, white.
    fn bmp_2x2() -> Vec<u8> {
        let mut file = b"BM".to_vec();
        file.extend((14u32 + 40 + 16).to_le_bytes());
        file.extend([0; 4]);
        file.extend(54u32.to_le_bytes());
        for value in [40u32, 2, 2] {
            file.extend(value.to_le_bytes());
        }
        file.extend(1u16.to_le_bytes());
        file.extend(24u16.to_le_bytes());
        file.extend([0; 24]);
        // Bottom row (blue, white), then the top row (red, green); BGR,
        // rows padded to 4 bytes.
        file.extend([0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0, 0]);
        file.extend([0, 0, 0xFF, 0, 0xFF, 0, 0, 0]);
        file
    }

    #[test]
    fn bitmap_files_are_read() {
        let surface = surface_from_bmp_file(&bmp_2x2()).unwrap();
        assert_eq!((surface.width, surface.height), (2, 2));
        assert_eq!(surface.get(0, 0), Some(0xFF0000));
        assert_eq!(surface.get(1, 0), Some(0x00FF00));
        assert_eq!(surface.get(0, 1), Some(0x0000FF));
        assert_eq!(surface.get(1, 1), Some(0xFFFFFF));
        assert!(surface_from_bmp_file(b"GIF89a").is_none());
        assert!(surface_from_bmp_file(&bmp_2x2()[..20]).is_none());
    }

    #[test]
    fn bitmaps_scale_to_the_size_asked_for() {
        let surface = surface_from_bmp_file(&bmp_2x2()).unwrap();
        let big = scaled_surface(&surface, 4, 6);
        assert_eq!((big.width, big.height), (4, 6));
        assert_eq!(big.get(1, 2), Some(0xFF0000));
        assert_eq!(big.get(3, 0), Some(0x00FF00));
        assert_eq!(big.get(3, 5), Some(0xFFFFFF));
        // #350: LoadImage's cx and cy are the program's; 64 Ki a side is
        // no surface (the caller fails it), not 16 Gi pixels.
        assert_eq!(scaled_surface(&surface, 0x1_0000, 0x1_0000).width, 2);
        // An RLE bitmap's biSizeImage of 4 GiB in a file of a few bytes
        // pads no further than a surface's pixels.
        let mut rle = bmp_2x2();
        rle[30..34].copy_from_slice(&1u32.to_le_bytes()); // BI_RLE8
        rle[28..30].copy_from_slice(&8u16.to_le_bytes());
        rle[34..38].copy_from_slice(&u32::MAX.to_le_bytes());
        let _ = surface_from_bmp_file(&rle);
    }

    #[test]
    fn anisotropic_mapping_scales() {
        let attrs = DcAttrs {
            map_mode: 8,
            window_ext: (100, 100),
            viewport_ext: (200, 50),
            ..DcAttrs::default()
        };
        assert_eq!(attrs.lp_to_dp(10, 10), (20, 5));
        assert_eq!(attrs.dp_to_lp(20, 5), (10, 10));
    }

    #[test]
    fn a_logical_point_maps_to_the_nearest_pixel() {
        // A 32 x 24 window on a 1-pixel viewport (a metafile's own window
        // played onto an MM_TEXT DC): Windows puts (16, 20) at pixel
        // (1, 1), a half and five sixths rounded, where cutting the
        // fraction off gave (0, 0) and lost the line drawn there (#658,
        // section 5 of testdata/clip658-windows.txt).
        let attrs = DcAttrs { map_mode: 8, window_ext: (32, 24), viewport_ext: (1, 1), ..DcAttrs::default() };
        assert_eq!(attrs.lp_to_dp(0, 20), (0, 1));
        assert_eq!(attrs.lp_to_dp(16, 20), (1, 1));
        assert_eq!(attrs.lp_to_dp(15, 11), (0, 0));
        // A half rounds up, negative ones too; a flipped axis the same.
        assert_eq!((scale_round(1, 1, 2), scale_round(-1, 1, 2), scale_round(-3, 1, 2)), (1, 0, -1));
        assert_eq!((scale_round(1, -1, 2), scale_round(1, 1, -2), scale_round(5, 3, 4)), (0, 0, 4));
    }

    // ── MaskBlt, PlgBlt, TransparentBlt, FrameRgn, round regions (#200) ──

    const RED: u32 = 0x0000_00FF; // COLORREFs
    const GREEN: u32 = 0x0000_FF00;
    const BLUE: u32 = 0x00FF_0000;
    const WHITE: u32 = 0x00FF_FFFF;
    const BLACK: u32 = 0;
    const MAGENTA: u32 = 0x00FF_00FF;

    fn setup() -> (ApiContext, Reads) {
        (ApiContext::default(), Reads(crate::win32::nt6::testing::Sparse::new(4), 0))
    }

    /// A memory DC with a `w` by `h` colour bitmap filled with `colour`.
    fn colour_dc(ctx: &ApiContext, memory: &mut Reads, w: u32, h: u32, colour: u32) -> u32 {
        let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(ctx, memory, "CreateBitmap", &[w, h, 1, 32, 0]);
        gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
        for y in 0..h {
            for x in 0..w {
                gdi(ctx, memory, "SetPixelV", &[dc, x, y, colour]);
            }
        }
        dc
    }

    /// A monochrome bitmap of `rows` ('1' white, '0' black).
    fn mono(ctx: &ApiContext, memory: &mut Reads, rows: &[&str]) -> u32 {
        let width = rows[0].len();
        let stride = width.div_ceil(16) * 2;
        let mut bits = vec![0u8; stride * rows.len()];
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                if c == '1' {
                    bits[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        memory.write_bytes(0x3000, &bits);
        gdi(ctx, memory, "CreateBitmap", &[width as u32, rows.len() as u32, 1, 1, 0x3000])
    }

    fn row(ctx: &ApiContext, memory: &mut Reads, dc: u32, y: u32, width: u32) -> Vec<u32> {
        (0..width).map(|x| gdi(ctx, memory, "GetPixel", &[dc, x, y])).collect()
    }

    #[test]
    fn mask_blt_applies_the_foreground_rop_where_the_mask_is_1_and_the_background_where_0() {
        let (ctx, mut memory) = setup();
        let src = colour_dc(&ctx, &mut memory, 4, 1, RED);
        let mask = mono(&ctx, &mut memory, &["1010"]);
        // MAKEROP4(SRCCOPY, DSTCOPY): the source where 1, the destination kept where 0.
        let dst = colour_dc(&ctx, &mut memory, 4, 1, WHITE);
        assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 4, 1, src, 0, 0, mask, 0, 0, 0xAACC_0020]), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [RED, WHITE, RED, WHITE]);
        // MAKEROP4(SRCCOPY, BLACKNESS): the background operation is
        // applied, not skipped.
        let dst = colour_dc(&ctx, &mut memory, 4, 1, WHITE);
        gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 4, 1, src, 0, 0, mask, 0, 0, 0x00CC_0020]);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [RED, BLACK, RED, BLACK]);
        // The mask's (1, 0) under the destination's left: shifted by one.
        let dst = colour_dc(&ctx, &mut memory, 4, 1, WHITE);
        gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 4, 1, src, 0, 0, mask, 1, 0, 0xAACC_0020]);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [WHITE, RED, WHITE, RED]);
    }

    #[test]
    fn mask_blt_repeats_a_small_mask_and_without_one_is_a_bitblt_with_the_foreground_rop() {
        let (ctx, mut memory) = setup();
        let src = colour_dc(&ctx, &mut memory, 6, 1, GREEN);
        let mask = mono(&ctx, &mut memory, &["10"]);
        let dst = colour_dc(&ctx, &mut memory, 6, 1, WHITE);
        gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 6, 1, src, 0, 0, mask, 0, 0, 0xAACC_0020]);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 6), [GREEN, WHITE, GREEN, WHITE, GREEN, WHITE]);
        let dst = colour_dc(&ctx, &mut memory, 6, 1, WHITE);
        assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dst, 1, 0, 4, 1, src, 0, 0, 0, 0, 0, 0xAACC_0020]), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 6), [WHITE, GREEN, GREEN, GREEN, GREEN, WHITE]);
    }

    #[test]
    fn mask_blt_with_a_colour_mask_fails_and_draws_nothing() {
        let (ctx, mut memory) = setup();
        let src = colour_dc(&ctx, &mut memory, 2, 1, RED);
        let colour_mask = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 1, 1, 32, 0]);
        let dst = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
        assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 2, 1, src, 0, 0, colour_mask, 0, 0, 0xAACC_0020]), 0);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [WHITE, WHITE]);
    }

    #[test]
    fn mask_blt_background_rop_can_use_the_brush() {
        // MAKEROP4(SRCCOPY, PATCOPY): the brush where the mask is 0.
        let (ctx, mut memory) = setup();
        let src = colour_dc(&ctx, &mut memory, 3, 1, RED);
        let mask = mono(&ctx, &mut memory, &["100"]);
        let dst = colour_dc(&ctx, &mut memory, 3, 1, WHITE);
        let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[BLUE]);
        gdi(&ctx, &mut memory, "SelectObject", &[dst, brush]);
        gdi(&ctx, &mut memory, "MaskBlt", &[dst, 0, 0, 3, 1, src, 0, 0, mask, 0, 0, 0xF0CC_0020]);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 3), [RED, BLUE, BLUE]);
    }

    /// A 2x2 source: red, green / blue, magenta.
    fn quad(ctx: &ApiContext, memory: &mut Reads) -> u32 {
        let src = colour_dc(ctx, memory, 2, 2, WHITE);
        for (x, y, c) in [(0, 0, RED), (1, 0, GREEN), (0, 1, BLUE), (1, 1, MAGENTA)] {
            gdi(ctx, memory, "SetPixelV", &[src, x, y, c]);
        }
        src
    }

    fn plg(ctx: &ApiContext, memory: &mut Reads, dst: u32, points: [(i32, i32); 3], src: u32, mask: u32) -> u32 {
        let bytes: Vec<u8> = points.iter().flat_map(|&(x, y)| [x.to_le_bytes(), y.to_le_bytes()].concat()).collect();
        memory.write_bytes(0x2000, &bytes);
        gdi(ctx, memory, "PlgBlt", &[dst, 0x2000, src, 0, 0, 2, 2, mask, 0, 0])
    }

    #[test]
    fn plg_blt_onto_an_upright_rectangle_is_a_stretched_copy() {
        let (ctx, mut memory) = setup();
        let src = quad(&ctx, &mut memory);
        let dst = colour_dc(&ctx, &mut memory, 5, 4, WHITE);
        assert_eq!(plg(&ctx, &mut memory, dst, [(1, 0), (5, 0), (1, 4)], src, 0), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 5), [WHITE, RED, RED, GREEN, GREEN]);
        assert_eq!(row(&ctx, &mut memory, dst, 3, 5), [WHITE, BLUE, BLUE, MAGENTA, MAGENTA]);
    }

    #[test]
    fn plg_blt_turns_the_source_with_the_parallelogram() {
        // Top-left to (2, 0), top-right to (2, 2), bottom-left to (0, 0):
        // a quarter turn clockwise. The top row (red, green) becomes the
        // right column, the left column (red, blue) the top row.
        let (ctx, mut memory) = setup();
        let src = quad(&ctx, &mut memory);
        let dst = colour_dc(&ctx, &mut memory, 2, 2, WHITE);
        plg(&ctx, &mut memory, dst, [(2, 0), (2, 2), (0, 0)], src, 0);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [BLUE, RED]);
        assert_eq!(row(&ctx, &mut memory, dst, 1, 2), [MAGENTA, GREEN]);
        // B left of A: mirrored, a rectangle with whole-pixel corners,
        // so as StretchBlt from 2 back 2, one further on: 1 and 2 (off
        // the surface), from green and red (Windows, #1045: in a
        // mapping that flips, 3 + 5 at 187 back is 183..188).
        let dst = colour_dc(&ctx, &mut memory, 2, 2, WHITE);
        plg(&ctx, &mut memory, dst, [(2, 0), (0, 0), (2, 2)], src, 0);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [WHITE, GREEN]);
    }

    #[test]
    fn plg_blt_copies_only_where_its_mask_is_1() {
        let (ctx, mut memory) = setup();
        let src = quad(&ctx, &mut memory);
        let mask = mono(&ctx, &mut memory, &["10", "01"]);
        let dst = colour_dc(&ctx, &mut memory, 2, 2, WHITE);
        plg(&ctx, &mut memory, dst, [(0, 0), (2, 0), (0, 2)], src, mask);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [RED, WHITE]);
        assert_eq!(row(&ctx, &mut memory, dst, 1, 2), [WHITE, MAGENTA]);
        // A colour mask is an error.
        let colour_mask = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 2, 1, 32, 0]);
        assert_eq!(plg(&ctx, &mut memory, dst, [(0, 0), (2, 0), (0, 2)], src, colour_mask), 0);
    }

    #[test]
    fn transparent_blt_stretches_and_leaves_out_the_key_colour() {
        let (ctx, mut memory) = setup();
        let src = colour_dc(&ctx, &mut memory, 2, 1, MAGENTA);
        gdi(&ctx, &mut memory, "SetPixelV", &[src, 1, 0, BLUE]);
        let dst = colour_dc(&ctx, &mut memory, 4, 2, WHITE);
        // MSIMG32's TransparentBlt is GDI32's GdiTransparentBlt.
        let msimg = crate::win32::dispatch_with_memory(&ctx, &mut memory, "MSIMG32.dll", &ImportName::ByName("TransparentBlt".into()), &[dst, 0, 0, 4, 2, src, 0, 0, 2, 1, MAGENTA], 0);
        assert_eq!(msimg.map(|o| o.value), Some(1));
        assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [WHITE, WHITE, BLUE, BLUE]);
        assert_eq!(row(&ctx, &mut memory, dst, 1, 4), [WHITE, WHITE, BLUE, BLUE]);
        // It does not mirror: a negative extent fails.
        assert_eq!(gdi(&ctx, &mut memory, "GdiTransparentBlt", &[dst, 4, 0, -4i32 as u32, 2, src, 0, 0, 2, 1, MAGENTA]), 0);
    }

    #[test]
    fn frame_rgn_fills_the_band_width_by_height_inside_the_region() {
        let (ctx, mut memory) = setup();
        let dst = colour_dc(&ctx, &mut memory, 9, 7, WHITE);
        let rgn = gdi(&ctx, &mut memory, "CreateRectRgn", &[1, 1, 8, 6]);
        let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[RED]);
        assert_eq!(gdi(&ctx, &mut memory, "FrameRgn", &[dst, rgn, brush, 2, 1]), 1);
        let (r, w) = (RED, WHITE);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 9), [w; 9]);
        assert_eq!(row(&ctx, &mut memory, dst, 1, 9), [w, r, r, r, r, r, r, r, w]);
        assert_eq!(row(&ctx, &mut memory, dst, 3, 9), [w, r, r, w, w, w, r, r, w]);
        assert_eq!(row(&ctx, &mut memory, dst, 5, 9), [w, r, r, r, r, r, r, r, w]);
        assert_eq!(row(&ctx, &mut memory, dst, 6, 9), [w; 9]);
    }

    #[test]
    fn round_and_elliptic_regions_leave_out_the_right_column_and_bottom_row() {
        let (ctx, mut memory) = setup();
        let bounds = |memory: &mut Reads, rgn: u32| {
            gdi(&ctx, memory, "GetRgnBox", &[rgn, 0x2000]);
            let b = memory.read_bytes(0x2000, 16).unwrap();
            [0, 4, 8, 12].map(|i| i32::from_le_bytes(b[i..i + 4].try_into().unwrap()))
        };
        let ellipse = gdi(&ctx, &mut memory, "CreateEllipticRgn", &[0, 0, 10, 10]);
        assert_eq!(bounds(&mut memory, ellipse), [0, 0, 9, 9]);
        let inside = |memory: &mut Reads, rgn: u32, x: u32, y: u32| gdi(&ctx, memory, "PtInRegion", &[rgn, x, y]);
        assert_eq!(inside(&mut memory, ellipse, 4, 4), 1);
        assert_eq!(inside(&mut memory, ellipse, 0, 0), 0, "a corner");
        assert_eq!(inside(&mut memory, ellipse, 3, 0), 1, "the top");
        let indirect = {
            let rect: Vec<u8> = [0i32, 0, 10, 10].iter().flat_map(|v| v.to_le_bytes()).collect();
            memory.write_bytes(0x2100, &rect);
            gdi(&ctx, &mut memory, "CreateEllipticRgnIndirect", &[0x2100])
        };
        assert_eq!(bounds(&mut memory, indirect), [0, 0, 9, 9]);
        let round = gdi(&ctx, &mut memory, "CreateRoundRectRgn", &[0, 0, 20, 12, 8, 6]);
        assert_eq!(bounds(&mut memory, round), [0, 0, 19, 11]);
        assert_eq!(inside(&mut memory, round, 0, 0), 0, "a rounded corner");
        assert_eq!(inside(&mut memory, round, 0, 5), 1, "the straight side");
        // Corners under 2: a rectangle, one smaller than CreateRectRgn's.
        let square = gdi(&ctx, &mut memory, "CreateRoundRectRgn", &[0, 0, 10, 10, 1, 1]);
        assert_eq!(bounds(&mut memory, square), [0, 0, 9, 9]);
        assert_eq!(inside(&mut memory, square, 0, 0), 1);
        // RectInRegion: any part of the rectangle in the region (WPF, #58).
        let overlaps = |memory: &mut Reads, rgn: u32, rect: [i32; 4]| {
            let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
            memory.write_bytes(0x2200, &bytes);
            gdi(&ctx, memory, "RectInRegion", &[rgn, 0x2200])
        };
        assert_eq!(overlaps(&mut memory, square, [5, 5, 30, 30]), 1);
        assert_eq!(overlaps(&mut memory, square, [12, 0, 30, 30]), 0);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[dc, 1]), 0, "the old layout: left to right");
        assert_eq!(gdi(&ctx, &mut memory, "SetLayout", &[0x10, 1]), u32::MAX, "no DC: GDI_ERROR (#805)");
        assert_eq!(gdi(&ctx, &mut memory, "GdiEntry13", &[]), 1, "the display mode's uniqueness");
    }
    // ── AlphaBlend, GetRegionData, ExtCreateRegion (#257, #258) ──

    /// BLENDFUNCTION { AC_SRC_OVER, 0, constant, format } as a DWORD.
    fn blend(constant: u32, format: u32) -> u32 {
        format << 24 | constant << 16
    }

    /// A memory DC with a top-down 32-bit DIB section of `pixels` (BGRA
    /// words, 0xAARRGGBB), `w` wide; its bits' address.
    fn section_dc(ctx: &ApiContext, memory: &mut Reads, w: u32, pixels: &[u32], at: u32) -> (u32, u32) {
        let h = pixels.len() as u32 / w;
        let header: Vec<u8> = [40u32, w, (-(h as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(at, &header);
        let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        let section = gdi(ctx, memory, "CreateDIBSection", &[dc, at, 0, at + 0x100, 0, 0]);
        let bits = memory.read_bytes(at + 0x100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        memory.write_bytes(bits, &bytes);
        gdi(ctx, memory, "SelectObject", &[dc, section]);
        (dc, bits)
    }

    fn words(memory: &mut Reads, at: u32, n: usize) -> Vec<u32> {
        memory.read_bytes(at, n * 4).unwrap().chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    }

    const PINK: u32 = 0x007F_7FFF; // RGB(255, 127, 127)

    #[test]
    fn alpha_blend_mixes_by_the_constant_alpha_and_stretches() {
        let (ctx, mut memory) = setup();
        // A quarter of blue over black: 255 * 64 / 255, rounded.
        let src = colour_dc(&ctx, &mut memory, 1, 1, BLUE);
        let dst = colour_dc(&ctx, &mut memory, 2, 1, BLACK);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 1, 1, src, 0, 0, 1, 1, blend(0x40, 0)]), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [0x40_0000, BLACK]);
        // Half of red over white.
        let red = colour_dc(&ctx, &mut memory, 1, 1, RED);
        let white = colour_dc(&ctx, &mut memory, 1, 1, WHITE);
        gdi(&ctx, &mut memory, "GdiAlphaBlend", &[white, 0, 0, 1, 1, red, 0, 0, 1, 1, blend(128, 0)]);
        assert_eq!(row(&ctx, &mut memory, white, 0, 1), [PINK]);
        // Fully opaque and stretched: a StretchBlt.
        let pair = colour_dc(&ctx, &mut memory, 2, 1, RED);
        gdi(&ctx, &mut memory, "SetPixelV", &[pair, 1, 0, GREEN]);
        let wide = colour_dc(&ctx, &mut memory, 4, 2, WHITE);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[wide, 0, 0, 4, 2, pair, 0, 0, 2, 1, blend(255, 0)]), 1);
        for y in 0..2 {
            assert_eq!(row(&ctx, &mut memory, wide, y, 4), [RED, RED, GREEN, GREEN]);
        }
    }

    #[test]
    fn alpha_blend_with_source_alpha_reads_a_premultiplied_32_bit_section() {
        let (ctx, mut memory) = setup();
        // Half-transparent red (premultiplied), then a clear pixel.
        let (src, _) = section_dc(&ctx, &mut memory, 2, &[0x8080_0000, 0x0000_0000], 0x1000);
        let dst = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
        // MSIMG32's AlphaBlend is GDI32's GdiAlphaBlend.
        let alpha_blend = |memory: &mut Reads, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "MSIMG32.dll", &ImportName::ByName("AlphaBlend".into()), args, 0).unwrap().value;
        assert_eq!(alpha_blend(&mut memory, &[dst, 0, 0, 2, 1, src, 0, 0, 2, 1, blend(255, 1)]), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 2), [PINK, WHITE]);
        // The constant alpha on top: half of opaque white over black.
        let black = colour_dc(&ctx, &mut memory, 1, 1, BLACK);
        let (opaque, _) = section_dc(&ctx, &mut memory, 1, &[0xFFFF_FFFF], 0x1400);
        alpha_blend(&mut memory, &[black, 0, 0, 1, 1, opaque, 0, 0, 1, 1, blend(128, 1)]);
        assert_eq!(row(&ctx, &mut memory, black, 0, 1), [0x80_8080]);
    }

    #[test]
    fn alpha_blend_into_a_32_bit_section_blends_its_alpha_and_keeps_the_rest() {
        let (ctx, mut memory) = setup();
        let (src, _) = section_dc(&ctx, &mut memory, 1, &[0x8080_0000], 0x1000);
        let (dst, bits) = section_dc(&ctx, &mut memory, 2, &[0x11FF_FFFF, 0x22FF_FFFF], 0x1400);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 1, 1, src, 0, 0, 1, 1, blend(255, 1)]), 1);
        // 0x80 + 0x11 * 127 / 255 rounded; the other pixel's alpha kept.
        assert_eq!(words(&mut memory, bits, 2), [0x88FF_7F7F, 0x22FF_FFFF]);
    }

    // ── Alpha bytes of 32-bit sections and bitmaps through GDI (#264, #265) ──

    /// A 32-bit section filled with 0xCC bytes (alpha 0xCC), as Wine's
    /// dib.c tests start each 32-bit drawing whose result they compare
    /// with Windows'.
    fn cc_section(ctx: &ApiContext, memory: &mut Reads, w: u32, h: u32, at: u32) -> (u32, u32) {
        section_dc(ctx, memory, w, &vec![0xCCCC_CCCC; (w * h) as usize], at)
    }

    fn le_words(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|p| p.to_le_bytes()).collect()
    }

    #[test]
    fn drawing_into_a_32_bit_section_keeps_the_alpha_of_pixels_it_does_not_draw() {
        let (ctx, mut memory) = setup();
        let (dc, bits) = cc_section(&ctx, &mut memory, 4, 1, 0x1000);
        // One pixel by SetPixel, one by PatBlt with a brush: alpha 0.
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, RED]);
        let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[BLUE]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, brush]);
        gdi(&ctx, &mut memory, "PatBlt", &[dc, 1, 0, 1, 1, 0x00F0_0021]);
        assert_eq!(words(&mut memory, bits, 4), [0x00FF_0000, 0x0000_00FF, 0xCCCC_CCCC, 0xCCCC_CCCC]);
        // GetPixel reads the colour only.
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 3, 0]), 0xCC_CCCC);
    }

    #[test]
    fn raster_operations_work_on_a_32_bit_sections_alpha_byte_as_windows() {
        let (ctx, mut memory) = setup();
        let (dc, bits) = cc_section(&ctx, &mut memory, 5, 1, 0x1000);
        let brush = gdi(&ctx, &mut memory, "CreateSolidBrush", &[WHITE]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, brush]);
        // DSTINVERT inverts the alpha too; PATINVERT (with alpha 0)
        // keeps it; WHITENESS sets it; BLACKNESS clears it; PATCOPY: 0.
        for (x, rop) in [(0, 0x0055_0009u32), (1, 0x005A_0049), (2, 0x00FF_0062), (3, 0x0000_0042), (4, 0x00F0_0021)] {
            gdi(&ctx, &mut memory, "PatBlt", &[dc, x, 0, 1, 1, rop]);
        }
        assert_eq!(words(&mut memory, bits, 5), [0x3333_3333, 0xCC33_3333, 0xFFFF_FFFF, 0, 0x00FF_FFFF]);
        // A pen's ROP2: R2_NOT inverts, R2_XORPEN keeps, R2_COPYPEN clears.
        let (dc, bits) = cc_section(&ctx, &mut memory, 3, 1, 0x2000);
        for (x, mode) in [(0u32, 6u32), (1, 7), (2, 13)] {
            gdi(&ctx, &mut memory, "SetROP2", &[dc, mode]);
            gdi(&ctx, &mut memory, "MoveToEx", &[dc, x, 0, 0]);
            gdi(&ctx, &mut memory, "LineTo", &[dc, x + 1, 0]);
        }
        assert_eq!(words(&mut memory, bits, 3), [0x3333_3333, 0xCCCC_CCCC, 0]);
    }

    #[test]
    fn a_copy_between_32_bit_sections_copies_alpha_and_one_from_24_bits_sets_0() {
        let (ctx, mut memory) = setup();
        let (src, _) = section_dc(&ctx, &mut memory, 2, &[0x8011_2233, 0x0044_5566], 0x1000);
        let (dst, bits) = cc_section(&ctx, &mut memory, 6, 1, 0x2000);
        gdi(&ctx, &mut memory, "BitBlt", &[dst, 0, 0, 2, 1, src, 0, 0, 0x00CC_0020]);
        // StretchBlt, twice as wide, pixel by pixel.
        gdi(&ctx, &mut memory, "StretchBlt", &[dst, 2, 0, 4, 1, src, 0, 0, 2, 1, 0x00CC_0020]);
        assert_eq!(words(&mut memory, bits, 6), [0x8011_2233, 0x0044_5566, 0x8011_2233, 0x8011_2233, 0x0044_5566, 0x0044_5566]);
        // SRCAND: the alpha bytes ANDed.
        let (dst, bits) = cc_section(&ctx, &mut memory, 2, 1, 0x3000);
        gdi(&ctx, &mut memory, "BitBlt", &[dst, 0, 0, 2, 1, src, 0, 0, 0x0088_00C6]);
        assert_eq!(words(&mut memory, bits, 2), [0x8000_0000, 0x0044_4444]);
        // From a 24-bit bitmap: alpha 0.
        let plain = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 24, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[plain, bitmap]);
        gdi(&ctx, &mut memory, "SetPixelV", &[plain, 0, 0, WHITE]);
        gdi(&ctx, &mut memory, "BitBlt", &[dst, 1, 0, 1, 1, plain, 0, 0, 0x00CC_0020]);
        assert_eq!(words(&mut memory, bits, 2), [0x8000_0000, 0x00FF_FFFF]);
        // Into a 24-bit bitmap the alpha goes nowhere.
        gdi(&ctx, &mut memory, "BitBlt", &[plain, 0, 0, 1, 1, src, 0, 0, 0x00CC_0020]);
        assert_eq!(ctx.shared.borrow().gdi.bitmap_surface(bitmap).unwrap().pixels, [0x11_2233]);
    }

    #[test]
    fn stretch_dibits_of_a_32_bit_dib_into_a_32_bit_section_copies_its_alpha() {
        let (ctx, mut memory) = setup();
        let (dst, bits) = cc_section(&ctx, &mut memory, 2, 1, 0x1000);
        let header: Vec<u8> = [40u32, 1, 1].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x2000, &header);
        memory.write_bytes(0x2100, &le_words(&[0x4012_3456]));
        gdi(&ctx, &mut memory, "StretchDIBits", &[dst, 0, 0, 1, 1, 0, 0, 1, 1, 0x2100, 0x2000, 0, 0x00CC_0020]);
        assert_eq!(words(&mut memory, bits, 2), [0x4012_3456, 0xCCCC_CCCC]);
    }

    /// A BITMAPINFOHEADER (`size` bytes, the rest of a V4/V5 header 0) of
    /// a `w` by `h` (top-down) DIB with `bpp` bits and `masks`
    /// (BI_BITFIELDS, at offset 40 whatever the header's size).
    #[test]
    fn a_24_bit_section_takes_no_room_for_the_colours_its_header_leaves_as_it_was() {
        // Windows 95 Paint's picture: a 24-bit BITMAPINFOHEADER whose
        // biClrUsed it never set (0x7FB77A72 on OTW). Room for that many
        // colours was 8,570,923,464 bytes, and the bare-metal kernel
        // stopped when its heap could not give them (#336). Windows makes
        // the section; only a table of up to 256 colours is read.
        let (ctx, mut memory) = setup();
        let mut header = bitfields_header(40, 4, 2, 24, None);
        header[32..36].copy_from_slice(&0x7FB7_7A72u32.to_le_bytes());
        memory.write_bytes(0x1000, &header);
        let info = read_dib_info(&mut memory, 0x1000, 0, &default_palette()).expect("a valid header");
        assert!(info.colors.is_empty());
        assert_eq!(info.colors.capacity(), 0, "no room asked for the colours above 8 bits a pixel");
        let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
        assert_ne!(bits, 0);
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 1, 0, 0x00_33_22_11]);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 1, 0]), 0x00_33_22_11);
        // (Top-down: the first row's second pixel, as blue, green, red.)
        assert_eq!(memory.read_bytes(bits + 3, 3).unwrap(), [0x33, 0x22, 0x11]);
        // An 8-bit header's biClrUsed past 256 means the whole table.
        let mut header = bitfields_header(40, 4, 2, 8, None);
        header[32..36].copy_from_slice(&0x7FB7_7A72u32.to_le_bytes());
        memory.write_bytes(0x3000, &header);
        let info = read_dib_info(&mut memory, 0x3000, 0, &default_palette()).expect("a valid header");
        assert_eq!((info.color_count, info.colors.len()), (256, 256));
    }

    #[test]
    fn a_palette_is_never_resized_past_a_words_entries() {
        // #350: ResizePalette(4 Gi) made 16 GiB of entries.
        let (ctx, mut memory) = setup();
        let log: Vec<u8> = [0x300u16, 1].iter().flat_map(|v| v.to_le_bytes()).chain([1u8, 2, 3, 0]).collect();
        memory.write_bytes(0x1000, &log);
        let palette = gdi(&ctx, &mut memory, "CreatePalette", &[0x1000]);
        assert_ne!(palette, 0);
        assert_eq!(gdi(&ctx, &mut memory, "ResizePalette", &[palette, u32::MAX]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "ResizePalette", &[palette, 0x1_0000]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "ResizePalette", &[palette, 16]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetPaletteEntries", &[palette, 0, 0, 0]), 16);
    }

    #[test]
    fn a_bitmap_too_large_to_make_is_null_and_not_the_kernels_heap() {
        // CreateBitmap / CreateCompatibleBitmap with sizes a program got
        // wrong (#348): 65535 by 65535 is 16 GiB of pixels. Windows
        // returns NULL with ERROR_NOT_ENOUGH_MEMORY; so does OTW, without
        // asking its heap.
        let (ctx, mut memory) = setup();
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        assert_eq!(gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[dc, 0xFFFF, 0xFFFF]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 8);
        ctx.shared.borrow_mut().last_error = 0;
        for bpp in [1, 24, 32] {
            assert_eq!(gdi(&ctx, &mut memory, "CreateBitmap", &[0x7FFF_FFFF, 0x7FFF_FFFF, 1, bpp, 0]), 0, "{bpp} bits");
            assert_eq!(ctx.shared.borrow().last_error, 8);
        }
        // One that fits is made.
        assert_ne!(gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[dc, 640, 480]), 0);
        assert_ne!(gdi(&ctx, &mut memory, "CreateBitmap", &[16, 16, 1, 32, 0]), 0);
        // GetDIBits with a header whose numbers no bitmap has: 0, with no
        // buffer of 8 GiB made for the lines (a width of 2^31 at 32 bits)
        // nor for a depth of 65535 bits.
        let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[16, 16, 1, 32, 0]);
        for (width, bpp) in [(0x7FFF_FFFFu32, 32u16), (16, 0xFFFF)] {
            let header: Vec<u8> = [40u32, width, 1].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, bpp].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
            memory.write_bytes(0x1000, &header);
            assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, bitmap, 0, 1, 0x8000, 0x1000, 0]), 0, "{width:#x} {bpp}");
        }
        // As it should be: the lines there are.
        let header: Vec<u8> = [40u32, 16, 16].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1000, &header);
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, bitmap, 0, 0x7FFF_FFFF, 0x8000, 0x1000, 0]), 16);
        // A surface asked for anyway (a place that cannot fail) is empty,
        // and a resize past the limit keeps the size it had.
        let mut surface = crate::win32::gfx::Surface::new(1 << 20, 1 << 20, 24);
        assert_eq!((surface.width, surface.height, surface.pixels.len()), (0, 0, 0));
        surface.resize(4, 4, 0);
        surface.resize(1 << 20, 1 << 20, 0);
        assert_eq!((surface.width, surface.height), (4, 4));
    }

    fn bitfields_header(size: u32, w: u32, h: u32, bpp: u16, masks: Option<(u32, u32, u32)>) -> Vec<u8> {
        let compression = if masks.is_some() { 3u32 } else { 0 };
        let mut header: Vec<u8> = [size, w, (-(h as i32)) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, bpp].iter().flat_map(|v| v.to_le_bytes())).chain(compression.to_le_bytes()).chain([0u8; 20]).collect();
        if let Some((r, g, b)) = masks {
            header.extend(le_words(&[r, g, b]));
        }
        header.resize(header.len().max(size as usize), 0);
        header
    }

    /// A DIB section made from `header` at `at`, selected into a new DC:
    /// (DC, section, bits).
    fn bitfields_section(ctx: &ApiContext, memory: &mut Reads, header: &[u8], at: u32) -> (u32, u32, u32) {
        memory.write_bytes(at, header);
        let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        let section = gdi(ctx, memory, "CreateDIBSection", &[dc, at, 0, at + 0x100, 0, 0]);
        assert_ne!(section, 0, "CreateDIBSection");
        let bits = words(memory, at + 0x100, 1)[0];
        gdi(ctx, memory, "SelectObject", &[dc, section]);
        (dc, section, bits)
    }

    fn halfwords(memory: &mut Reads, at: u32, n: usize) -> Vec<u16> {
        memory.read_bytes(at, n * 2).unwrap().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
    }

    #[test]
    fn a_field_reads_its_top_8_bits_repeating_short_ones_and_writes_its_top_bits() {
        // 565: red 5 bits, green 6.
        let (red, green) = (Field::of(0xF800), Field::of(0x07E0));
        assert_eq!((red.put(0xFF), green.put(0xFF), red.put(0x84)), (0xF800, 0x07E0, 0x8000));
        assert_eq!((red.get(0xF800), green.get(0x07E0), red.get(0x0800), green.get(0x0020)), (0xFF, 0xFF, 0x08, 0x04));
        // 10 bits: the top 8 read, written with the low 2 bits 0.
        let wide = Field::of(0x3FF0_0000);
        assert_eq!((wide.put(0xFF), wide.put(0x80), wide.get(0x3FF0_0000), wide.get(0x2030_0000)), (0x3FC0_0000, 0x2000_0000, 0xFF, 0x80));
        // A mask of 0, and one of all 32 bits (its top byte).
        assert_eq!((Field::of(0).put(0xFF), Field::of(0).get(!0)), (0, 0));
        assert_eq!((Field::of(!0).put(0xAB), Field::of(!0).get(0xAB00_0000)), (0xAB00_0000, 0xAB));
        // Only the lowest run of a broken mask counts.
        assert_eq!(Field::of(0xF0F0), Field::of(0x00F0));
    }

    #[test]
    fn a_565_section_gets_565_pixels_and_keeps_the_ones_it_does_not_draw() {
        let (ctx, mut memory) = setup();
        let header = bitfields_header(40, 4, 1, 16, Some((0xF800, 0x07E0, 0x001F)));
        let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
        memory.write_bytes(bits, &[0x34, 0x12, 0x34, 0x12, 0x34, 0x12, 0xFF, 0xFF]);
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, RED]);
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 1, 0, 0x00_FF00]);
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 2, 0, BLUE]);
        assert_eq!(halfwords(&mut memory, bits, 4), [0xF800, 0x07E0, 0x001F, 0xFFFF]);
        // GetPixel reads 565: 0x1234 is (2, 17, 20), (0x10, 0x45, 0xA5).
        memory.write_bytes(bits, &[0x34, 0x12]);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 0, 0]), 0xA5_4510);
        // GetObject: a DIBSECTION with BI_BITFIELDS and the masks.
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[section, 84, 0x3000]), 84);
        assert_eq!(words(&mut memory, 0x3000 + 24 + 16, 1), [3]);
        assert_eq!(words(&mut memory, 0x3000 + 64, 3), [0xF800, 0x07E0, 0x001F]);
    }

    #[test]
    fn a_16_bit_bi_rgb_section_is_555_and_keeps_its_top_bit() {
        let (ctx, mut memory) = setup();
        let header = bitfields_header(40, 2, 1, 16, None);
        let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
        memory.write_bytes(bits, &[0xFF, 0xFF, 0xFF, 0xFF]);
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, RED]);
        assert_eq!(halfwords(&mut memory, bits, 2), [0x7C00, 0xFFFF]);
        // As on Windows its DIBSECTION says BI_BITFIELDS, 555.
        gdi(&ctx, &mut memory, "GetObjectA", &[section, 84, 0x3000]);
        assert_eq!(words(&mut memory, 0x3000 + 40, 1), [3]);
        assert_eq!(words(&mut memory, 0x3000 + 64, 3), [0x7C00, 0x03E0, 0x001F]);
    }

    #[test]
    fn a_pixel_drawn_in_the_colour_it_had_is_written_whole() {
        // A bottom-up 3x2 555 section (rows of 8 bytes, 2 of them padding),
        // all 0xFF: each pixel white with the unused top bit set. Windows
        // writes a drawn pixel whole, white as 0x7FFF, though it was white
        // already; the others keep their top bit (#321).
        let (ctx, mut memory) = setup();
        let mut header = bitfields_header(40, 3, 2, 16, None);
        header[8..12].copy_from_slice(&2i32.to_le_bytes());
        let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
        memory.write_bytes(bits, &[0xFF; 16]);
        // (1, 0): the top row, the section's second line.
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 1, 0, WHITE]);
        assert_eq!(halfwords(&mut memory, bits, 8), [0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF, 0xFFFF, 0xFFFF]);
        // WHITENESS over the first two pixels of the bottom row.
        gdi(&ctx, &mut memory, "PatBlt", &[dc, 0, 1, 2, 1, 0x00FF_0062]);
        assert_eq!(halfwords(&mut memory, bits, 8), [0x7FFF, 0x7FFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF, 0xFFFF, 0xFFFF]);
        // A copy from a white bitmap (the rows' fast path) onto (2, 0).
        let white = colour_dc(&ctx, &mut memory, 1, 1, WHITE);
        gdi(&ctx, &mut memory, "BitBlt", &[dc, 2, 0, 1, 1, white, 0, 0, 0x00CC_0020]);
        assert_eq!(halfwords(&mut memory, bits, 8), [0x7FFF, 0x7FFF, 0xFFFF, 0xFFFF, 0xFFFF, 0x7FFF, 0x7FFF, 0xFFFF]);
        // SetDIBits writes the lines it is given whole: line 0 (the bottom row).
        let mut info = bitfields_header(40, 3, 2, 16, None);
        info[8..12].copy_from_slice(&2i32.to_le_bytes());
        memory.write_bytes(0x2000, &info);
        memory.write_bytes(0x2100, &[0xFF, 0x7F, 0xFF, 0x7F, 0xFF, 0x7F, 0, 0]);
        let section = gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 7]);
        let other = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 1, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, other]);
        memory.write_bytes(bits, &[0xFF; 16]);
        assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[0, section, 0, 1, 0x2100, 0x2000, 0]), 1);
        assert_eq!(halfwords(&mut memory, bits, 8), [0x7FFF, 0x7FFF, 0x7FFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF]);
    }

    #[test]
    fn without_knowing_what_was_drawn_a_pixel_of_the_colour_it_had_keeps_its_bits() {
        // 555 pixels, the second line's: 0xFFFF and 0x7FFF are both white.
        let fields = Fields::of(masks_of(16, None));
        let old = [0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00];
        let mut new = [0xFF, 0x7F, 0x1F, 0x00, 0xFF, 0x7F, 0x00, 0x00];
        keep_undrawn(fields, (16, 2, -2), None, &old, &mut new);
        assert_eq!(new, [0xFF, 0xFF, 0x1F, 0x00, 0xFF, 0xFF, 0x00, 0x00]);
        // Knowing it: the pixel drawn (bit 2, the second line's first) whole.
        let mut new = [0xFF, 0x7F, 0x1F, 0x00, 0xFF, 0x7F, 0x00, 0x00];
        keep_undrawn(fields, (16, 2, -2), Some(&[0b100]), &old, &mut new);
        assert_eq!(new, [0xFF, 0xFF, 0x00, 0x00, 0xFF, 0x7F, 0x00, 0x00]);
    }

    #[test]
    fn a_10_10_10_section_gets_its_fields_and_keeps_the_pixels_it_does_not_draw() {
        let (ctx, mut memory) = setup();
        let header = bitfields_header(40, 3, 1, 32, Some((0x3FF0_0000, 0x000F_FC00, 0x0000_03FF)));
        let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
        memory.write_bytes(bits, &le_words(&[0, 0xFFFF_FFFF, 0x200F_F004]));
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, WHITE]);
        assert_eq!(words(&mut memory, bits, 3), [0x3FCF_F3FC, 0xFFFF_FFFF, 0x200F_F004]);
        // Not 0x00RRGGBB: GetPixel reads the fields (0x200, 0x3FC, 0x004).
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 2, 0]), 0x01_FF80);
    }

    #[test]
    fn a_v5_headers_masks_are_its_own_fields() {
        // A BITMAPV5HEADER (124 bytes) with BI_BITFIELDS: bV5RedMask.. at
        // offset 40, no masks after the header.
        let (ctx, mut memory) = setup();
        let header = bitfields_header(124, 1, 1, 16, Some((0xF800, 0x07E0, 0x001F)));
        assert_eq!(header.len(), 124);
        let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 0, 0x00_FF00]);
        assert_eq!(halfwords(&mut memory, bits, 1), [0x07E0]);
        gdi(&ctx, &mut memory, "GetObjectA", &[section, 84, 0x3000]);
        assert_eq!(words(&mut memory, 0x3000 + 64, 3), [0xF800, 0x07E0, 0x001F]);
        // StretchDIBits of a V5 565 DIB: its pixels after the 124 bytes.
        let (dst, dst_bits) = cc_section(&ctx, &mut memory, 1, 1, 0x4000);
        memory.write_bytes(0x5000, &header);
        memory.write_bytes(0x5100, &[0x1F, 0x00]);
        gdi(&ctx, &mut memory, "StretchDIBits", &[dst, 0, 0, 1, 1, 0, 0, 1, 1, 0x5100, 0x5000, 0, 0x00CC_0020]);
        assert_eq!(words(&mut memory, dst_bits, 1)[0] & 0xFF_FFFF, 0xFF);
    }

    #[test]
    fn bitfields_windows_refuses() {
        let (ctx, mut memory) = setup();
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let mut create = |header: Vec<u8>, usage: u32| {
            memory.write_bytes(0x1000, &header);
            gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, usage, 0x1800, 0, 0])
        };
        // A mask of 0; BI_BITFIELDS at 24 bits; with DIB_PAL_COLORS.
        assert_eq!(create(bitfields_header(40, 2, 2, 16, Some((0, 0, 0))), 0), 0);
        assert_eq!(create(bitfields_header(40, 2, 2, 16, Some((3, 0, 7))), 0), 0);
        assert_eq!(create(bitfields_header(40, 2, 2, 24, Some((0xFF_0000, 0xFF00, 0xFF))), 0), 0);
        assert_eq!(create(bitfields_header(40, 2, 2, 16, Some((0xF800, 0x07E0, 0x001F))), 1), 0);
        // Garbage is fine.
        assert_ne!(create(bitfields_header(40, 2, 2, 16, Some((0x55, 0x44, 0x33))), 0), 0);
        // SetDIBits refuses a 0 mask too; StretchDIBits does not.
        let bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[0, 2, 2]);
        memory.write_bytes(0x2000, &bitfields_header(40, 2, 2, 16, Some((0, 0, 0))));
        assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[dc, bitmap, 0, 1, 0x3000, 0x2000, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
        assert_ne!(gdi(&ctx, &mut memory, "StretchDIBits", &[dc, 0, 0, 1, 1, 0, 0, 1, 1, 0x3000, 0x2000, 0, 0x00CC_0020]), 0);
    }

    #[test]
    fn get_dibits_writes_the_sections_masks_and_lays_pixels_out_by_them() {
        let (ctx, mut memory) = setup();
        let header = bitfields_header(40, 2, 1, 16, Some((0xF800, 0x07E0, 0x001F)));
        let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &header, 0x1000);
        memory.write_bytes(bits, &[0x00, 0xF8, 0x1F, 0x00]);
        // The query: 16 bits, BI_BITFIELDS, the masks not yet.
        memory.write_bytes(0x2000, &[0u8; 52]);
        memory.write_bytes(0x2000, &40u32.to_le_bytes());
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 0, 0, 0x2000, 0]), 1);
        assert_eq!(halfwords(&mut memory, 0x2000 + 14, 1), [16]);
        assert_eq!(words(&mut memory, 0x2000 + 16, 1), [3]);
        assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0, 0, 0]);
        // With bits: the section's masks, its pixels as they are.
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]), 1);
        assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0xF800, 0x07E0, 0x001F]);
        assert_eq!(halfwords(&mut memory, 0x3000, 2), [0xF800, 0x001F]);
        // Asked for BI_RGB: 555 pixels (no masks written past the header, #383).
        memory.write_bytes(0x2000 + 16, &0u32.to_le_bytes());
        gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]);
        assert_eq!(halfwords(&mut memory, 0x3000, 2), [0x7C00, 0x001F]);
        // 32-bit BI_BITFIELDS with the caller's masks, red and blue swapped.
        memory.write_bytes(0x4000, &bitfields_header(40, 2, 1, 32, Some((0xFF, 0xFF00, 0xFF_0000))));
        gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x5000, 0x4000, 0]);
        assert_eq!(words(&mut memory, 0x4000 + 40, 3), [0xFF, 0xFF00, 0xFF_0000]);
        assert_eq!(words(&mut memory, 0x5000, 2), [0xFF, 0xFF_0000]);
        // BI_BITFIELDS at 24 bits fails.
        memory.write_bytes(0x4000, &bitfields_header(40, 2, 1, 24, Some((0xFF, 0xFF00, 0xFF_0000))));
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x5000, 0x4000, 0]), 0);
    }

    #[test]
    fn get_dibits_asked_for_bi_rgb_writes_nothing_past_a_bitmapinfoheader() {
        // #383: Qt (qt_imageFromWinIconHBITMAP) reads its own 32-bit
        // BI_RGB section back with GetDIBits into a BITMAPINFO on its
        // stack (a 40-byte header and one colour); the masks written at
        // +40..+52 ran over the /GS cookie after it.
        let (ctx, mut memory) = setup();
        let (dc, section, bits) = bitfields_section(&ctx, &mut memory, &bitfields_header(40, 2, 1, 32, None), 0x1000);
        memory.write_bytes(bits, &le_words(&[0x0012_3456, 0x00AB_CDEF]));
        memory.write_bytes(0x2000, &bitfields_header(40, 2, 1, 32, None));
        memory.write_bytes(0x2000 + 40, &le_words(&[0xC0C0_C0C0, 0xC0C0_C0C0, 0xC0C0_C0C0]));
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]), 1);
        assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0xC0C0_C0C0; 3], "nothing written past the header");
        assert_eq!(words(&mut memory, 0x3000, 2), [0x0012_3456, 0x00AB_CDEF]);
        // A 16-bit one too.
        let (dc, section, _) = bitfields_section(&ctx, &mut memory, &bitfields_header(40, 2, 1, 16, Some((0xF800, 0x07E0, 0x001F))), 0x5000);
        memory.write_bytes(0x2000, &bitfields_header(40, 2, 1, 16, None));
        memory.write_bytes(0x2000 + 40, &le_words(&[0xC0C0_C0C0, 0xC0C0_C0C0, 0xC0C0_C0C0]));
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x2000, 0]), 1);
        assert_eq!(words(&mut memory, 0x2000 + 40, 3), [0xC0C0_C0C0; 3]);
        // A V5 header has the masks as its own fields: they are filled in.
        memory.write_bytes(0x6000, &bitfields_header(124, 2, 1, 16, None));
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, section, 0, 1, 0x3000, 0x6000, 0]), 1);
        assert_eq!(words(&mut memory, 0x6000 + 40, 3), [0xF800, 0x07E0, 0x001F]);
    }

    #[test]
    fn set_dibits_and_a_dib_file_decode_by_the_masks() {
        let (ctx, mut memory) = setup();
        let (dc, _, bits) = bitfields_section(&ctx, &mut memory, &bitfields_header(40, 2, 1, 32, None), 0x1000);
        let bitmap = gdi(&ctx, &mut memory, "GetCurrentObject", &[dc, 7]);
        // A 565 DIB into a 32-bit section.
        memory.write_bytes(0x2000, &bitfields_header(40, 2, 1, 16, Some((0xF800, 0x07E0, 0x001F))));
        memory.write_bytes(0x3000, &[0xE0, 0x07, 0x00, 0xF8]);
        assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[dc, bitmap, 0, 1, 0x3000, 0x2000, 0]), 1);
        assert_eq!(words(&mut memory, bits, 2), [0x00_FF00, 0xFF_0000]);
        // A packed 10-10-10 DIB (a .bmp's), its pixels after the masks.
        let mut file = bitfields_header(40, 1, 1, 32, Some((0x3FF0_0000, 0x000F_FC00, 0x0000_03FF)));
        file.extend(le_words(&[0x3FF0_0000]));
        let mut bmp = b"BM".to_vec();
        bmp.extend(le_words(&[14 + file.len() as u32, 0, 0]));
        bmp.extend(&file);
        let surface = surface_from_bmp_file(&bmp).unwrap();
        assert_eq!(surface.get(0, 0), Some(0xFF_0000));
    }

    #[test]
    fn text_drawn_into_a_32_bit_section_has_alpha_0_and_the_rest_keeps_its_own() {
        let (ctx, mut memory) = setup();
        let (dc, bits) = section_dc(&ctx, &mut memory, 40, &[0xFF00_0000; 40 * 20], 0x1000);
        gdi(&ctx, &mut memory, "SetBkMode", &[dc, 1]);
        gdi(&ctx, &mut memory, "SetTextColor", &[dc, WHITE]);
        memory.write_bytes(0x3000, b"Ii");
        gdi(&ctx, &mut memory, "TextOutA", &[dc, 2, 2, 0x3000, 2]);
        let pixels = words(&mut memory, bits, 40 * 20);
        assert!(pixels.iter().any(|p| p & 0xFF_FFFF != 0), "some text");
        assert!(pixels.iter().all(|p| (p & 0xFF_FFFF != 0) == (p >> 24 == 0)), "alpha 0 exactly where text is");
    }

    #[test]
    fn a_32_bit_bitmap_keeps_the_alpha_it_is_given_and_gives_it_back() {
        let (ctx, mut memory) = setup();
        // CreateBitmap(2, 1, 1, 32, bits): the alpha kept.
        memory.write_bytes(0x1000, &le_words(&[0x8080_0000, 0x00FF_FFFF]));
        let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 1, 1, 32, 0x1000]);
        // BITMAP: bmWidthBytes 8, bmBitsPixel 32.
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[bitmap, 24, 0x2000]), 24);
        assert_eq!(words(&mut memory, 0x200C, 1), [8]);
        assert_eq!(memory.read_bytes(0x2012, 2).unwrap(), [32, 0]);
        // GetBitmapBits: its size without a buffer, then the bytes.
        assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[bitmap, 0, 0]), 8);
        assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[bitmap, 100, 0x3000]), 8);
        assert_eq!(words(&mut memory, 0x3000, 2), [0x8080_0000, 0x00FF_FFFF]);
        // SetBitmapBits, then GetDIBits as 32-bit BI_RGB.
        memory.write_bytes(0x1000, &le_words(&[0x4020_1008, 0xC0FF_EEDD]));
        assert_eq!(gdi(&ctx, &mut memory, "SetBitmapBits", &[bitmap, 8, 0x1000]), 8);
        let header: Vec<u8> = [40u32, 2, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x4000, &header);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[dc, bitmap, 0, 1, 0x5000, 0x4000, 0]), 1);
        assert_eq!(words(&mut memory, 0x5000, 2), [0x4020_1008, 0xC0FF_EEDD]);
        // Of a part of a row, only its whole pixels: 6 bytes, 1 pixel.
        memory.write_bytes(0x1000, &le_words(&[0x1111_1111, 0x2222_2222]));
        assert_eq!(gdi(&ctx, &mut memory, "SetBitmapBits", &[bitmap, 6, 0x1000]), 6);
        assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[bitmap, 8, 0x3000]), 8);
        assert_eq!(words(&mut memory, 0x3000, 2), [0x1111_1111, 0xC0FF_EEDD]);
        // AlphaBlend uses it: premultiplied half red over white.
        memory.write_bytes(0x1000, &le_words(&[0x8080_0000]));
        let half = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 1, 1, 32, 0x1000]);
        let src = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        gdi(&ctx, &mut memory, "SelectObject", &[src, half]);
        let dst = colour_dc(&ctx, &mut memory, 1, 1, WHITE);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 1, 1, src, 0, 0, 1, 1, blend(255, 1)]), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 1), [PINK]);
    }

    /// In a 64-bit process BITMAP's bmBits is 8 bytes at offset 24
    /// (BITMAP is 32 bytes), and DIBSECTION is 104.
    #[test]
    fn get_object_lays_a_bitmap_out_for_a_64_bit_process() {
        let ctx = ApiContext::default();
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(8), 0);
        let (_, bits) = section_dc(&ctx, &mut memory, 2, &[0, 0], 0x1000);
        let section = ctx.shared.borrow().gdi.objects.iter().find_map(|(handle, object)| matches!(object, GdiObject::Bitmap(Bitmap { dib: Some(_), .. })).then_some(*handle)).unwrap();
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[section, 0, 0]), 32, "a BITMAP without room for more");
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[section, 200, 0x3000]), 104);
        assert_eq!(memory.read_bytes(0x3000 + 18, 2).unwrap(), [32, 0], "bmBitsPixel");
        assert_eq!(memory.read_bytes(0x3000 + 24, 8).unwrap(), (bits as u64).to_le_bytes(), "bmBits");
        assert_eq!(words(&mut memory, 0x3000 + 32, 2), [40, 2], "the BITMAPINFOHEADER after it");
    }

    #[test]
    fn bitmap_bits_of_24_bit_and_monochrome_bitmaps_are_rows_of_16_bit_words() {
        let (ctx, mut memory) = setup();
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let colour = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 2, 1, 24, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, colour]);
        gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 1, 0x0033_2211]);
        // 3 bytes a row, padded to 4.
        assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[colour, 0, 0]), 8);
        assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[colour, 8, 0x1000]), 8);
        assert_eq!(memory.read_bytes(0x1000, 8).unwrap(), [0, 0, 0, 0, 0x33, 0x22, 0x11, 0]);
        // 18 pixels of 1 bit: 3 bytes, padded to 4.
        let mask = mono(&ctx, &mut memory, &["100000000000000001"]);
        assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[mask, u32::MAX, 0x2000]), 4);
        assert_eq!(memory.read_bytes(0x2000, 4).unwrap(), [0x80, 0x00, 0x40, 0x00]);
        assert_eq!(gdi(&ctx, &mut memory, "SetBitmapBits", &[mask, 0, 0]), 0, "no bits");
        assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[0x1234, 4, 0x2000]), 0, "not a bitmap");
    }

    /// #644: CreateDC of the printer, "OTW PDF", with a DEVMODEW for
    /// landscape: GetDeviceCaps answers for that page at 300 dpi
    /// (DT_RASPRINTER, its size in mm and dots, no unprintable edge);
    /// without a DEVMODE (CreateDCA, CreateICA) A4 portrait; another
    /// printer is none. DeleteDC forgets the page.
    #[test]
    fn the_printers_dc_answers_for_its_page() {
        let (ctx, mut memory) = setup();
        memory.write_bytes(0x100, b"WINSPOOL\0");
        memory.write_bytes(0x200, b"OTW PDF\0");
        // A DEVMODEW, as CreateDCW passes it on: told apart by its size.
        printer::write_devmode(&mut memory, 0x400, true, printer::Page { paper: printer::DMPAPER_A4, landscape: true });
        let dc = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0x200, 0, 0x400]);
        assert_ne!(dc, 0);
        let caps = |memory: &mut Reads, dc: u32, index: u32| gdi(&ctx, memory, "GetDeviceCaps", &[dc, index]) as i32;
        assert_eq!((caps(&mut memory, dc, 2), caps(&mut memory, dc, 88), caps(&mut memory, dc, 90)), (2, 300, 300));
        assert_eq!((caps(&mut memory, dc, 8), caps(&mut memory, dc, 10)), (3507, 2480), "landscape A4 in dots");
        assert_eq!((caps(&mut memory, dc, 4), caps(&mut memory, dc, 6)), (297, 210));
        assert_eq!((caps(&mut memory, dc, 110), caps(&mut memory, dc, 111), caps(&mut memory, dc, 112)), (3507, 2480, 0));
        memory.write_bytes(0x300, b"OTW PDF\0");
        let ic = gdi(&ctx, &mut memory, "CreateICA", &[0, 0x300, 0, 0]);
        assert_eq!((caps(&mut memory, ic, 8), caps(&mut memory, ic, 10)), (2480, 3507), "A4 portrait");
        memory.write_bytes(0x300, b"HP LaserJet\0");
        assert_eq!(gdi(&ctx, &mut memory, "CreateDCA", &[0, 0x300, 0, 0]), 0, "no other printer");
        gdi(&ctx, &mut memory, "DeleteDC", &[dc]);
        assert!(!ctx.shared.borrow().gdi.printers.contains_key(&dc));
    }

    /// #268: the display is 32 bits a pixel, and a bitmap compatible with
    /// it keeps the alpha a program puts in it, so AlphaBlend with
    /// AC_SRC_ALPHA uses it.
    #[test]
    fn the_display_is_32_bits_a_pixel_and_its_compatible_bitmaps_keep_alpha() {
        let (ctx, mut memory) = setup();
        memory.write_bytes(0x100, b"DISPLAY\0");
        let screen = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0, 0, 0]);
        assert_eq!(gdi(&ctx, &mut memory, "GetDeviceCaps", &[screen, 12]), 32, "BITSPIXEL");
        assert_eq!(gdi(&ctx, &mut memory, "GetDeviceCaps", &[screen, 14]), 1, "PLANES");
        assert_eq!(gdi(&ctx, &mut memory, "GetDeviceCaps", &[screen, 108]), 24, "COLORRES");
        // A 2x1 top-down 32-bit BI_RGB DIB: half-transparent red
        // (premultiplied) and a transparent pixel.
        let header: Vec<u8> = [40u32, 2, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1800, &header);
        memory.write_bytes(0x1900, &[0x00, 0x00, 0x80, 0x80, 0, 0, 0, 0]);
        let compatible = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 2, 1]);
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[compatible, 24, 0x2000]), 24);
        assert_eq!(memory.read_bytes(0x2000 + 18, 2).unwrap(), [32, 0], "bmBitsPixel");
        assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[screen, compatible, 0, 1, 0x1900, 0x1800, 0]), 1);
        let source = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
        gdi(&ctx, &mut memory, "SelectObject", &[source, compatible]);
        let dst = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 1, source, 0, 0, 2, 1, blend(255, 1)]), 1);
        let [pink, kept] = row(&ctx, &mut memory, dst, 0, 2)[..] else { unreachable!() };
        assert_eq!(pink & 0xFF, 0xFF, "red over white: {pink:06x}");
        assert!((0x7E..=0x80).contains(&(pink >> 8 & 0xFF)) && (0x7E..=0x80).contains(&(pink >> 16)), "half of white's green and blue: {pink:06x}");
        assert_eq!(kept, WHITE, "a transparent pixel leaves the white");
        // GetDIBits gives the alpha back.
        assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[screen, compatible, 0, 1, 0x1A00, 0x1800, 0]), 1);
        assert_eq!(memory.read_bytes(0x1A00, 8).unwrap(), [0x00, 0x00, 0x80, 0x80, 0, 0, 0, 0]);
        // CreateDIBitmap makes the same 32-bit bitmap; with a monochrome
        // DC, both make monochrome ones.
        let made = gdi(&ctx, &mut memory, "CreateDIBitmap", &[screen, 0x1800, 4, 0x1900, 0x1800, 0]);
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[made, 24, 0x2000]), 24);
        assert_eq!(memory.read_bytes(0x2000 + 18, 2).unwrap(), [32, 0]);
        let mono_dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let mono_bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[mono_dc, 2, 1]);
        assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[mono_bitmap, 24, 0x2000]), 24);
        assert_eq!(memory.read_bytes(0x2000 + 18, 2).unwrap(), [1, 0]);
    }

    #[test]
    fn alpha_blend_refuses_what_windows_refuses_and_draws_nothing() {
        let (ctx, mut memory) = setup();
        let src = colour_dc(&ctx, &mut memory, 2, 2, RED);
        let dst = colour_dc(&ctx, &mut memory, 4, 4, WHITE);
        let try_blend = |memory: &mut Reads, d: [i32; 4], s: [i32; 4], function: u32| {
            let args = [dst, d[0] as u32, d[1] as u32, d[2] as u32, d[3] as u32, src, s[0] as u32, s[1] as u32, s[2] as u32, s[3] as u32, function];
            gdi(&ctx, memory, "GdiAlphaBlend", &args)
        };
        // No mirroring.
        assert_eq!(try_blend(&mut memory, [4, 0, -4, 2], [0, 0, 2, 2], blend(255, 0)), 0);
        assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [2, 0, -2, 2], blend(255, 0)), 0);
        // The source rectangle inside the source.
        assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [1, 0, 2, 2], blend(255, 0)), 0);
        assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [-1, 0, 2, 2], blend(255, 0)), 0);
        // Only AC_SRC_OVER, and no AlphaFormat but AC_SRC_ALPHA.
        assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [0, 0, 2, 2], blend(255, 0) | 1), 0);
        assert_eq!(try_blend(&mut memory, [0, 0, 2, 2], [0, 0, 2, 2], blend(255, 2)), 0);
        assert!((0..4).all(|y| row(&ctx, &mut memory, dst, y, 4) == [WHITE; 4]), "nothing drawn");
        // AC_SRC_ALPHA wants 32 bits a pixel: not a 24-bit section, nor a
        // monochrome bitmap. A compatible bitmap is the display's 32 bits
        // (#268), so it can.
        let header: Vec<u8> = [40u32, 2, 2].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 24].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
        memory.write_bytes(0x1800, &header);
        let low = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[low, 0x1800, 0, 0x1900, 0, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[low, section]);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, low, 0, 0, 2, 2, blend(255, 1)]), 0);
        let mask = mono(&ctx, &mut memory, &["11", "11"]);
        let mono_dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        gdi(&ctx, &mut memory, "SelectObject", &[mono_dc, mask]);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, mono_dc, 0, 0, 2, 2, blend(255, 1)]), 0);
        let compatible = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let red = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[0, 2, 2]);
        gdi(&ctx, &mut memory, "SelectObject", &[compatible, red]);
        gdi(&ctx, &mut memory, "BitBlt", &[compatible, 0, 0, 2, 2, src, 0, 0, 0x00CC_0020]);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, compatible, 0, 0, 2, 2, blend(255, 1)]), 1);
        // The copy gave its pixels the source's alpha, 0: red added to white.
        assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [WHITE; 4]);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 2, compatible, 0, 0, 2, 2, blend(255, 0)]), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 0, 4), [RED, RED, WHITE, WHITE], "without AC_SRC_ALPHA it is opaque");
        // A 32-bit DDB's own alpha counts: SetPixel left it 0, so red is
        // added to white.
        assert_eq!(try_blend(&mut memory, [0, 2, 2, 2], [0, 0, 2, 2], blend(255, 1)), 1);
        assert_eq!(row(&ctx, &mut memory, dst, 2, 4), [WHITE, WHITE, WHITE, WHITE]);
        // Overlapping rectangles on one DC.
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 1, 1, 2, 2, dst, 0, 0, 2, 2, blend(255, 0)]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 2, 2, 2, 2, dst, 0, 0, 2, 2, blend(255, 0)]), 1);
    }

    /// A region of two overlapping squares, (0, 0)-(10, 10) and (5, 5)-(15, 15).
    fn two_squares(ctx: &ApiContext, memory: &mut Reads) -> u32 {
        let a = gdi(ctx, memory, "CreateRectRgn", &[5, 5, 15, 15]);
        let b = gdi(ctx, memory, "CreateRectRgn", &[0, 0, 10, 10]);
        assert_eq!(gdi(ctx, memory, "CombineRgn", &[a, a, b, 2]), 3, "COMPLEXREGION");
        a
    }

    #[test]
    fn get_region_data_writes_the_header_and_the_rectangles_in_bands() {
        let (ctx, mut memory) = setup();
        let rgn = two_squares(&ctx, &mut memory);
        // No buffer: the size it needs; too small: 0; else the size given.
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 0, 0]), 32 + 3 * 16);
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 79, 0x4000]), 0);
        assert_eq!(words(&mut memory, 0x4000, 1), [0], "nothing written");
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 100, 0x4000]), 100);
        #[rustfmt::skip]
        let want = [
            32, 1, 3, 48,   // dwSize, RDH_RECTANGLES, nCount, nRgnSize
            0, 0, 15, 15,   // rcBound
            0, 0, 10, 5,
            0, 5, 15, 10,
            5, 10, 15, 15,
        ];
        assert_eq!(words(&mut memory, 0x4000, 20), want);
        // Two halves of a rectangle are one rectangle, a simple region.
        let left = gdi(&ctx, &mut memory, "CreateRectRgn", &[0, 0, 5, 10]);
        let right = gdi(&ctx, &mut memory, "CreateRectRgn", &[5, 0, 10, 10]);
        assert_eq!(gdi(&ctx, &mut memory, "CombineRgn", &[left, left, right, 2]), 2, "SIMPLEREGION");
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[left, 0, 0]), 48);
        // An empty region: the header alone, its box empty.
        let empty = gdi(&ctx, &mut memory, "CreateRectRgn", &[0, 0, 0, 0]);
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[empty, 32, 0x5000]), 32);
        assert_eq!(words(&mut memory, 0x5000, 8), [32, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[0x1234, 0, 0]), 0, "not a region");
    }

    /// Write an RGNDATA of `rects` with header dwSize `size`, at `at`.
    fn rgndata(memory: &mut Reads, at: u32, size: u32, rects: &[[i32; 4]]) {
        let mut data: Vec<u32> = vec![size, 1, rects.len() as u32, 16 * rects.len() as u32, 0, 0, 0, 0];
        data.extend(rects.iter().flatten().map(|v| *v as u32));
        let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(at, &bytes);
    }

    fn rgn_box(ctx: &ApiContext, memory: &mut Reads, rgn: u32) -> [u32; 4] {
        gdi(ctx, memory, "GetRgnBox", &[rgn, 0x7000]);
        words(memory, 0x7000, 4).try_into().unwrap()
    }

    #[test]
    fn ext_create_region_builds_the_region_of_region_data() {
        let (ctx, mut memory) = setup();
        // Back from GetRegionData: the same rectangles.
        let rgn = two_squares(&ctx, &mut memory);
        gdi(&ctx, &mut memory, "GetRegionData", &[rgn, 80, 0x4000]);
        let copy = gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 80, 0x4000]);
        assert_ne!(copy, 0);
        gdi(&ctx, &mut memory, "GetRegionData", &[copy, 80, 0x5000]);
        assert_eq!(words(&mut memory, 0x5000, 20), words(&mut memory, 0x4000, 20));
        // Out of order, overlapping and empty rectangles: their union.
        rgndata(&mut memory, 0x6000, 32, &[[5, 0, 10, 10], [0, 0, 5, 10], [3, 3, 3, 9], [8, 8, 2, 2]]);
        let joined = gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 96, 0x6000]);
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[joined, 0, 0]), 48, "one rectangle");
        assert_eq!(rgn_box(&ctx, &mut memory, joined), [0, 0, 10, 10]);
        // Wine's test of Windows: half as wide, moved by (20, 40).
        rgndata(&mut memory, 0x6000, 32, &[[0, 0, 10, 10]]);
        let xform: Vec<u8> = [0.5f32, 0.0, 0.0, 1.0, 20.0, 40.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        memory.write_bytes(0x6800, &xform);
        let moved = gdi(&ctx, &mut memory, "ExtCreateRegion", &[0x6800, 48, 0x6000]);
        assert_eq!(rgn_box(&ctx, &mut memory, moved), [20, 40, 25, 50]);
        assert_eq!(gdi(&ctx, &mut memory, "GetRegionData", &[moved, 0, 0]), 48);
        // nCount is not checked against the size, only the header's.
        assert_ne!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 47, 0x6000]), 0);
        assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 31, 0x6000]), 0);
        // No data, or a header's dwSize under 32: no region.
        assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 48, 0]), 0);
        rgndata(&mut memory, 0x6000, 31, &[[0, 0, 10, 10]]);
        assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 48, 0x6000]), 0);
        rgndata(&mut memory, 0x6000, 0, &[[0, 0, 10, 10]]);
        assert_eq!(gdi(&ctx, &mut memory, "ExtCreateRegion", &[0, 48, 0x6000]), 0);
    }

    // ── GradientFill (#267) ──

    use crate::win32::gradient::{tests as gradient_tests, Vertex};

    const RECT_H: u32 = 0;
    const RECT_V: u32 = 1;
    const TRIANGLE: u32 = 2;

    /// TRIVERTEXes at 0x2000 and a mesh of `indices` at 0x2800.
    fn gradient_args(memory: &mut Reads, vertices: &[Vertex], indices: &[usize]) -> (u32, u32) {
        let bytes: Vec<u8> = vertices
            .iter()
            .flat_map(|v| {
                let mut b = Vec::new();
                b.extend_from_slice(&v.x.to_le_bytes());
                b.extend_from_slice(&v.y.to_le_bytes());
                for c in [v.red, v.green, v.blue, v.alpha] {
                    b.extend_from_slice(&c.to_le_bytes());
                }
                b
            })
            .collect();
        memory.write_bytes(0x2000, &bytes);
        let mesh: Vec<u8> = indices.iter().flat_map(|&i| (i as u32).to_le_bytes()).collect();
        memory.write_bytes(0x2800, &mesh);
        (0x2000, 0x2800)
    }

    fn fill(ctx: &ApiContext, memory: &mut Reads, dc: u32, vertices: &[Vertex], indices: &[usize], mode: u32) -> u32 {
        let (v, mesh) = gradient_args(memory, vertices, indices);
        let shapes = indices.len() as u32 / if mode == TRIANGLE { 3 } else { 2 };
        gdi(ctx, memory, "GdiGradientFill", &[dc, v, vertices.len() as u32, mesh, shapes, mode])
    }

    fn vertex(x: i32, y: i32, red: u16, green: u16, blue: u16, alpha: u16) -> Vertex {
        Vertex { x, y, red, green, blue, alpha }
    }

    /// dib.c's 512x512 bottom-up section of `bpp` bits (BI_BITFIELDS with
    /// `masks`) filled with 0xCC bytes; its DC, bits and size.
    fn dib_c_section(ctx: &ApiContext, memory: &mut Reads, bpp: u32, masks: Option<[u32; 3]>) -> (u32, u32, usize) {
        let compression = if masks.is_some() { 3u32 } else { 0 };
        let mut header: Vec<u8> = [40u32, 512, 512].iter().flat_map(|v| v.to_le_bytes()).collect();
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&(bpp as u16).to_le_bytes());
        header.extend_from_slice(&compression.to_le_bytes());
        header.extend_from_slice(&[0u8; 20]);
        for mask in masks.unwrap_or_default() {
            header.extend_from_slice(&mask.to_le_bytes());
        }
        memory.write_bytes(0x1000, &header);
        let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        let section = gdi(ctx, memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
        let bits = memory.read_bytes(0x1100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        let size = 512 * 512 * bpp as usize / 8;
        memory.write_bytes(bits, &vec![0xCC; size]);
        gdi(ctx, memory, "SelectObject", &[dc, section]);
        (dc, bits, size)
    }

    /// dib.c's gradient calls through GdiGradientFill on such a section,
    /// as dib.c makes them: the SHA-1 of the bits after the rectangles and
    /// after the triangles, each from 0xCC bytes.
    fn dib_c_gradients(ctx: &ApiContext, memory: &mut Reads, bpp: u32, masks: Option<[u32; 3]>) -> [String; 2] {
        let (dc, bits, size) = dib_c_section(ctx, memory, bpp, masks);
        let hash = |memory: &mut Reads| -> String {
            let picture = memory.read_bytes(bits, size).unwrap();
            memory.write_bytes(bits, &vec![0xCC; size]);
            crate::win32::hash::sha1(&picture).iter().map(|b| format!("{b:02x}")).collect()
        };
        let (mut v, rects) = gradient_tests::dib_c_rects();
        let mesh: Vec<usize> = rects.iter().flatten().copied().collect();
        assert_eq!(fill(ctx, memory, dc, &v, &mesh, RECT_H), 1);
        v.iter_mut().for_each(|v| v.y += 250);
        assert_eq!(fill(ctx, memory, dc, &v, &mesh, RECT_V), 1);
        let rectangles = hash(memory);
        let (mut v, triangles) = gradient_tests::dib_c_triangles();
        let mesh: Vec<usize> = triangles.iter().flatten().copied().collect();
        assert_eq!(fill(ctx, memory, dc, &v, &mesh[..21], TRIANGLE), 1);
        v.iter_mut().for_each(|v| v.y += 100);
        assert_eq!(fill(ctx, memory, dc, &v, &mesh[21..], TRIANGLE), 1);
        [rectangles, hash(memory)]
    }

    #[test]
    fn gradient_fill_draws_windows_pictures_into_32_bit_sections_with_their_alpha() {
        let (ctx, mut memory) = setup();
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, None), gradient_tests::WINDOWS_A8R8G8B8);
        // With BI_BITFIELDS (the standard masks) Windows writes alpha 0.
        let (ctx, mut memory) = setup();
        let masks = Some([0xFF_0000, 0xFF00, 0xFF]);
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, masks), gradient_tests::WINDOWS_A8R8G8B8_BITFIELDS);
    }

    #[test]
    fn gradient_fill_draws_windows_pictures_into_24_and_16_bit_sections() {
        let (ctx, mut memory) = setup();
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 24, None), gradient_tests::WINDOWS_24);
        // Dithered, and the unused top bit of the 0xCCCC pixels not drawn
        // kept (#269).
        let (ctx, mut memory) = setup();
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 16, None), gradient_tests::WINDOWS_R5G5B5);
    }

    #[test]
    fn gradient_fill_draws_windows_pictures_into_sections_with_other_masks() {
        let (ctx, mut memory) = setup();
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, Some([0xFF, 0xFF00, 0xFF_0000])), gradient_tests::WINDOWS_A8B8G8R8);
        let (ctx, mut memory) = setup();
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, Some([0x3FF0_0000, 0xF_FC00, 0x3FF])), gradient_tests::WINDOWS_R10G10B10);
        // Fields under 8 bits: many triangle pixels come out in the colour
        // the 0xCC bytes already had, and are written whole all the same,
        // 0 outside the masks (#321).
        let (ctx, mut memory) = setup();
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 32, Some([0x3_F000, 0xFC0, 0x3F])), gradient_tests::WINDOWS_R6G6B6);
        let (ctx, mut memory) = setup();
        assert_eq!(dib_c_gradients(&ctx, &mut memory, 16, Some([0xF00, 0xF0, 0xF])), gradient_tests::WINDOWS_R4G4B4);
    }

    #[test]
    fn gradient_fill_writes_the_alpha_of_32_bit_rgb_sections_only() {
        // Alpha 0x8000 to 0xFF00 over two pixels: 0x80 and 0xBF; the
        // pixel past the right vertex keeps its 0xCC bytes.
        let pair = [vertex(0, 0, 0xFF00, 0, 0, 0x8000), vertex(2, 1, 0, 0, 0xFF00, 0xFF00)];
        let (ctx, mut memory) = setup();
        let (dc, bits) = cc_section(&ctx, &mut memory, 3, 1, 0x1000);
        assert_eq!(fill(&ctx, &mut memory, dc, &pair, &[0, 1], RECT_H), 1);
        assert_eq!(words(&mut memory, bits, 3), [0x80FF_0000, 0xBF7F_007F, 0xCCCC_CCCC]);
        // A 24-bit bitmap: the colours alone.
        let dc24 = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = gdi(&ctx, &mut memory, "CreateBitmap", &[2, 1, 1, 24, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc24, bitmap]);
        assert_eq!(fill(&ctx, &mut memory, dc24, &pair, &[0, 1], RECT_H), 1);
        assert_eq!(row(&ctx, &mut memory, dc24, 0, 2), [0x00_00FF, 0x7F_007F]);
        // With BI_BITFIELDS (the standard masks) the alpha is 0: Wine's
        // "Windows bug: no alpha on a8r8g8b8 created with bitfields".
        let mut header: Vec<u8> = [40u32, 3, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        header.extend_from_slice(&[1, 0, 32, 0, 3, 0, 0, 0]);
        header.extend_from_slice(&[0u8; 20]);
        for mask in [0xFF_0000u32, 0xFF00, 0xFF] {
            header.extend_from_slice(&mask.to_le_bytes());
        }
        memory.write_bytes(0x1000, &header);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
        let bits = memory.read_bytes(0x1100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        memory.write_bytes(bits, &[0xCC; 12]);
        assert_eq!(fill(&ctx, &mut memory, dc, &pair, &[0, 1], RECT_H), 1);
        assert_eq!(words(&mut memory, bits, 3), [0x00FF_0000, 0x007F_007F, 0xCCCC_CCCC]);
    }

    #[test]
    fn gradient_fill_goes_through_the_mapping_mode_and_the_clip() {
        let (ctx, mut memory) = setup();
        let dc = colour_dc(&ctx, &mut memory, 6, 1, WHITE);
        // The viewport origin moves the vertices two pixels right; the
        // clip leaves out the first of the four columns.
        gdi(&ctx, &mut memory, "SetViewportOrgEx", &[dc, 2, 0, 0]);
        gdi(&ctx, &mut memory, "IntersectClipRect", &[dc, 1, 0, 10, 1]);
        let pair = [vertex(0, 0, 0xFF00, 0, 0, 0), vertex(4, 1, 0, 0, 0, 0)];
        assert_eq!(fill(&ctx, &mut memory, dc, &pair, &[0, 1], RECT_H), 1);
        // GetPixel too reads logical points, and outside the clip gives
        // CLR_INVALID.
        assert_eq!(row(&ctx, &mut memory, dc, 0, 4), [u32::MAX, 0xBF, 0x7F, 0x3F]);
        // Red 255, 191, 127, 63 from device x = 2; the first is clipped.
        gdi(&ctx, &mut memory, "SetViewportOrgEx", &[dc, 0, 0, 0]);
        gdi(&ctx, &mut memory, "SelectClipRgn", &[dc, 0]);
        assert_eq!(row(&ctx, &mut memory, dc, 0, 6), [WHITE, WHITE, WHITE, 0xBF, 0x7F, 0x3F]);
    }

    #[test]
    fn gradient_fill_dithers_into_16_bit_and_monochrome_bitmaps() {
        // 16 bits: red 0x8400 is 16 or 17 of 31 by the 4x4 matrix.
        let (ctx, mut memory) = setup();
        let mut header: Vec<u8> = [40u32, 4, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        header.extend_from_slice(&[1, 0, 16, 0]);
        header.extend_from_slice(&[0u8; 24]);
        memory.write_bytes(0x1000, &header);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let section = gdi(&ctx, &mut memory, "CreateDIBSection", &[dc, 0x1000, 0, 0x1100, 0, 0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, section]);
        let bits = memory.read_bytes(0x1100, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap();
        let flat = vertex(0, 0, 0x8400, 0, 0, 0);
        assert_eq!(fill(&ctx, &mut memory, dc, &[flat, Vertex { x: 4, y: 1, ..flat }], &[0, 1], RECT_H), 1);
        let pixels: Vec<u16> = memory.read_bytes(bits, 8).unwrap().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        assert_eq!(pixels, [16 << 10, 17 << 10, 16 << 10, 17 << 10]);
        // Monochrome: black to white is 0, 0, 127 and 254 grey after the
        // 16x16 matrix's 0, 128, 32, 160; the nearest of black and white.
        let mono_dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        let bitmap = mono(&ctx, &mut memory, &["0000"]);
        gdi(&ctx, &mut memory, "SelectObject", &[mono_dc, bitmap]);
        let ramp = [vertex(0, 0, 0, 0, 0, 0), vertex(4, 1, 0xFF00, 0xFF00, 0xFF00, 0)];
        assert_eq!(fill(&ctx, &mut memory, mono_dc, &ramp, &[0, 1], RECT_H), 1);
        assert_eq!(row(&ctx, &mut memory, mono_dc, 0, 4), [BLACK, BLACK, BLACK, WHITE]);
    }

    #[test]
    fn gradient_fill_fails_as_windows_does() {
        // dlls/gdi32/tests/bitmap.c's test_GdiGradientFill, on Windows.
        let (ctx, mut memory) = setup();
        let dc = colour_dc(&ctx, &mut memory, 32, 32, WHITE);
        let vt = [
            vertex(2, 2, 0xff00, 0, 0, 0x8000),
            vertex(10, 10, 0, 0xff00, 0, 0x8000),
            vertex(20, 10, 0, 0, 0xff00, 0xff00),
        ];
        let (v, mesh) = gradient_args(&mut memory, &vt, &[0, 1, 2, 3]);
        let call = |memory: &mut Reads, args: [u32; 6]| -> (u32, u32) {
            ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
            let result = gdi(&ctx, memory, "GdiGradientFill", &args);
            (result, ctx.shared.borrow().last_error)
        };
        assert_eq!(call(&mut memory, [dc, v, 3, mesh, 1, RECT_H]).0, 1);
        const INVALID: u32 = 87; // ERROR_INVALID_PARAMETER
        for args in [
            [dc, v, 3, mesh, 1, 3],
            [0xDEAD, v, 3, mesh, 1, RECT_H],
            [0, 0, 0, mesh, 1, RECT_H],
            [dc, 0, 0, mesh, 1, RECT_H],
            [dc, 0, 3, mesh, 1, RECT_H],
            [dc, v, 3, 0, 0, RECT_H],
            [dc, v, 3, 0, 1, RECT_H],
            [dc, v, 3, mesh, 0, RECT_H],
        ] {
            assert_eq!(call(&mut memory, args), (0, INVALID), "{args:x?}");
        }
        // An index past the vertices ({2, 3}): no error set.
        assert_eq!(call(&mut memory, [dc, v, 3, mesh, 2, RECT_H]), (0, 0xDEAD_BEEF));
        // One vertex: {0, 0} draws nothing and succeeds.
        let (v, mesh) = gradient_args(&mut memory, &vt, &[0, 0, 0, 0, 1, 2, 0, 2, 1, 0, 1, 1]);
        assert_eq!(call(&mut memory, [dc, v, 1, mesh, 1, RECT_H]).0, 1);
        assert_eq!(call(&mut memory, [dc, v, 1, mesh, 0, TRIANGLE]), (0, INVALID));
        assert_eq!(call(&mut memory, [dc, v, 1, mesh, 1, TRIANGLE]).0, 1);
        assert_eq!(call(&mut memory, [dc, v, 3, mesh, 3, TRIANGLE]).0, 1);
        // {0, 1, 1}: no area but rows to draw; fails, no error set.
        assert_eq!(call(&mut memory, [dc, v, 3, mesh, 4, TRIANGLE]), (0, 0xDEAD_BEEF));
        // {1, 1, 1}: nothing to draw.
        let (v, mesh) = gradient_args(&mut memory, &vt, &[1, 1, 1]);
        assert_eq!(call(&mut memory, [dc, v, 3, mesh, 1, TRIANGLE]).0, 1);
    }

    #[test]
    fn msimg32_gradient_fill_is_gdi32s_gdi_gradient_fill() {
        let (ctx, mut memory) = setup();
        let dc = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
        let (v, mesh) = gradient_args(&mut memory, &[vertex(0, 0, 0, 0xFF00, 0, 0), vertex(1, 1, 0, 0, 0, 0)], &[0, 1]);
        let result = crate::win32::dispatch_with_memory(&ctx, &mut memory, "MSIMG32.dll", &ImportName::ByName("GradientFill".into()), &[dc, v, 2, mesh, 1, RECT_V], 0);
        assert_eq!(result.map(|r| r.value), Some(1));
        assert_eq!(row(&ctx, &mut memory, dc, 0, 2), [GREEN, WHITE]);
    }

    // ── What GDIBLT.EXE checked besides (gdiblt.c until #1048, #893) ──
    //
    // The guest's other checks are the tests above, value for value; these
    // are the ones it made that no test here did.

    #[test]
    fn transparent_blt_does_not_compare_a_32_bit_dibs_alpha_byte() {
        // A 32-bit DIB's 0xFFFFFFFF is white: with white as the key it is
        // left out, whatever its alpha byte.
        let (ctx, mut memory) = setup();
        let (src, _) = section_dc(&ctx, &mut memory, 1, &[0xFFFF_FFFF], 0x1000);
        let one = colour_dc(&ctx, &mut memory, 1, 1, 0x56_3412);
        assert_eq!(gdi(&ctx, &mut memory, "GdiTransparentBlt", &[one, 0, 0, 1, 1, src, 0, 0, 1, 1, WHITE]), 1);
        assert_eq!(row(&ctx, &mut memory, one, 0, 1), [0x56_3412]);
    }

    #[test]
    fn round_and_elliptic_regions_start_where_windows_starts_them() {
        let (ctx, mut memory) = setup();
        let ellipse = gdi(&ctx, &mut memory, "CreateEllipticRgn", &[0, 0, 10, 10]);
        let top: Vec<u32> = (0..4).map(|x| gdi(&ctx, &mut memory, "PtInRegion", &[ellipse, x, 0])).collect();
        assert_eq!(top, [0, 0, 0, 1], "the ellipse's top row starts at x 3");
        let round = gdi(&ctx, &mut memory, "CreateRoundRectRgn", &[0, 0, 20, 12, 8, 6]);
        let top: Vec<u32> = (0..3).map(|x| gdi(&ctx, &mut memory, "PtInRegion", &[round, x, 0])).collect();
        assert_eq!(top, [0, 0, 1], "the rounded corner's top row starts at x 2");
    }

    #[test]
    fn gradient_fill_draws_the_guests_small_pictures() {
        let (ctx, mut memory) = setup();
        // Vertical, moved a row down by the viewport origin: rows 1 to 4
        // from green down to (not including) black.
        let tall = colour_dc(&ctx, &mut memory, 1, 6, WHITE);
        gdi(&ctx, &mut memory, "SetViewportOrgEx", &[tall, 0, 1, 0]);
        assert_eq!(fill(&ctx, &mut memory, tall, &[vertex(0, 0, 0, 0xFF00, 0, 0), vertex(1, 4, 0, 0, 0, 0)], &[0, 1], RECT_V), 1);
        gdi(&ctx, &mut memory, "SetViewportOrgEx", &[tall, 0, 0, 0]);
        let column: Vec<u32> = (0..6).map(|y| gdi(&ctx, &mut memory, "GetPixel", &[tall, 0, y])).collect();
        assert_eq!(column, [WHITE, GREEN, 0x00_BF00, 0x00_7F00, 0x00_3F00, WHITE]);
        // A triangle: red (0, 0), green (4, 0), blue (0, 4); at (1, 1) the
        // weights 8, 4, 4 of 16. Rows of 4, 3, 2, 1 pixels.
        let square = colour_dc(&ctx, &mut memory, 5, 5, WHITE);
        let tri = [vertex(0, 0, 0xFF00, 0, 0, 0), vertex(4, 0, 0, 0xFF00, 0, 0), vertex(0, 4, 0, 0, 0xFF00, 0)];
        assert_eq!(fill(&ctx, &mut memory, square, &tri, &[2, 0, 1], TRIANGLE), 1);
        let at = |memory: &mut Reads, x: u32, y: u32| gdi(&ctx, memory, "GetPixel", &[square, x, y]);
        assert_eq!([at(&mut memory, 0, 0), at(&mut memory, 1, 1)], [RED, 0x3F_3F7F]);
        assert_eq!([at(&mut memory, 3, 0), at(&mut memory, 4, 0)], [0x00_BF3F, WHITE]);
        assert_eq!([at(&mut memory, 2, 2), at(&mut memory, 0, 3), at(&mut memory, 1, 3)], [WHITE, 0xBF_003F, WHITE]);
        // (4, 0), (0, 4), (0, 4): rows but no area. Refused, no error set.
        ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
        assert_eq!(fill(&ctx, &mut memory, square, &tri, &[1, 2, 2], TRIANGLE), 0);
        assert_eq!(ctx.shared.borrow().last_error, 0xDEAD_BEEF);
    }

    /// A visible window at (300, 200) with a surface; its DC from GetDC.
    fn window_dc(ctx: &ApiContext, memory: &mut Reads, hwnd: u32, size: (i32, i32), style: u32) -> u32 {
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, x: 300, y: 200, width: size.0, height: size.1, style, visible: true, ..Default::default() });
            crate::win32::user::ensure_surface(&mut shared, hwnd);
        }
        user32(ctx, memory, "GetDC", &[hwnd])
    }

    fn user32(ctx: &ApiContext, memory: &mut Reads, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    #[test]
    fn mask_blt_draws_on_a_windows_client_area() {
        // An overlapped window (a caption and a frame round its client
        // area): the DC's (0, 0) is the client area's.
        let (ctx, mut memory) = setup();
        let dc = window_dc(&ctx, &mut memory, 0x1_0040, (200, 120), 0x10CF_0000);
        gdi(&ctx, &mut memory, "PatBlt", &[dc, 0, 0, 8, 1, 0x00FF_0062]);
        let src = colour_dc(&ctx, &mut memory, 4, 1, GREEN);
        let mask = mono(&ctx, &mut memory, &["1010"]);
        assert_eq!(gdi(&ctx, &mut memory, "MaskBlt", &[dc, 2, 0, 4, 1, src, 0, 0, mask, 0, 0, 0xAACC_0020]), 1);
        assert_eq!(row(&ctx, &mut memory, dc, 0, 8), [WHITE, WHITE, GREEN, WHITE, GREEN, WHITE, WHITE, WHITE]);
        assert_eq!(user32(&ctx, &mut memory, "ReleaseDC", &[0x1_0040, dc]), 1);
    }

    #[test]
    fn a_window_regions_dc_draws_and_reads_only_inside_it() {
        // SetWindowRgn (#259) through the calls a program makes: a popup
        // 40 by 30 with an elliptic region.
        let (ctx, mut memory) = setup();
        const WINDOW: u32 = 0x1_0050;
        let dc = window_dc(&ctx, &mut memory, WINDOW, (40, 30), 0x9000_0000);
        user32(&ctx, &mut memory, "ReleaseDC", &[WINDOW, dc]);
        let ellipse = gdi(&ctx, &mut memory, "CreateEllipticRgn", &[0, 0, 40, 30]);
        assert_eq!(user32(&ctx, &mut memory, "SetWindowRgn", &[WINDOW, ellipse, 1]), 1);
        // The mouse: the corner is not the window's, the middle is.
        assert_ne!(user32(&ctx, &mut memory, "WindowFromPoint", &[300, 200]), WINDOW);
        assert_eq!(user32(&ctx, &mut memory, "WindowFromPoint", &[320, 215]), WINDOW);
        // Drawing: clipped to the ellipse; outside it GetPixel has no pixel.
        let dc = user32(&ctx, &mut memory, "GetDC", &[WINDOW]);
        gdi(&ctx, &mut memory, "PatBlt", &[dc, 0, 0, 40, 30, 0x00FF_0062]);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 20, 15]), WHITE);
        assert_eq!(gdi(&ctx, &mut memory, "GetPixel", &[dc, 0, 0]), u32::MAX, "CLR_INVALID: outside the clip");
        user32(&ctx, &mut memory, "ReleaseDC", &[WINDOW, dc]);
        // A null region: the rectangle again.
        assert_eq!(user32(&ctx, &mut memory, "SetWindowRgn", &[WINDOW, 0, 1]), 1);
        assert_eq!(user32(&ctx, &mut memory, "GetWindowRgnBox", &[WINDOW, 0x2000]), 0);
        assert_eq!(user32(&ctx, &mut memory, "WindowFromPoint", &[300, 200]), WINDOW);
    }
}
