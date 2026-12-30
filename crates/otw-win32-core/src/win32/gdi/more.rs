//! State of GDI's less used corners (#2261): a DC's meta region, bounds
//! rectangle and colour space, the colour spaces a program made, the
//! gamma ramp it set and the display adapter handles D3DKMT gave it. The
//! functions are in `smallapi::gdi32_dc`, `smallapi::gdi32_icm` and
//! `smallapi::gdi32_kmt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::{DcAttrs, GdiState};
use crate::win32::gfx::{Rect, Region};

/// What a DC keeps besides its drawing attributes (saved and restored
/// with them by SaveDC and RestoreDC).
#[derive(Clone, Debug, Default)]
pub struct DcMore {
    /// SetMetaRgn's region: every clip region the program made a meta
    /// region, intersected. While it is there and the program selected no
    /// clip region since, `DcAttrs::clip` holds a copy of it (drawing is
    /// clipped to it), which is no clip region of the program's
    /// ([`DcAttrs::own_clip`]).
    pub meta: Option<Region>,
    /// SetBoundsRect(DCB_ENABLE): bounds are being accumulated.
    pub bounds_on: bool,
    /// The bounds rectangle, when it is set.
    pub bounds: Option<Rect>,
    /// SetColorSpace's colour space (0: the default one).
    pub color_space: u32,
    /// SetICMMode(ICM_ON).
    pub icm_on: bool,
}

impl DcAttrs {
    /// The clip region the program selected: `clip`, unless that is the
    /// meta region standing in for none.
    pub fn own_clip(&self) -> Option<Region> {
        match (&self.clip, &self.more.meta) {
            (Some(clip), Some(meta)) if clip == meta => None,
            (clip, _) => clip.clone(),
        }
    }

    /// GetRandomRgn's APIRGN: the clip and meta regions together.
    pub fn clip_and_meta(&self) -> Option<Region> {
        match (&self.clip, &self.more.meta) {
            (Some(clip), Some(meta)) => Some(clip.intersect(meta)),
            (Some(region), None) | (None, Some(region)) => Some(region.clone()),
            (None, None) => None,
        }
    }
}

/// LCS_sRGB: the type of the default colour space.
pub const LCS_SRGB: u32 = 0x7352_4742;
/// LCS_WINDOWS_COLOR_SPACE.
pub const LCS_WINDOWS: u32 = 0x5769_6E20;

/// A logical colour space (LOGCOLORSPACE without its header).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorSpace {
    pub kind: u32,
    pub intent: u32,
    /// lcsEndpoints: a CIEXYZTRIPLE's 36 bytes.
    pub endpoints: Vec<u8>,
    pub gamma: [u32; 3],
    /// lcsFilename, without its terminator.
    pub file: Vec<u16>,
}

impl ColorSpace {
    /// The colour space a DC has from the start: sRGB, LCS_GM_IMAGES,
    /// gamma 2.2 (0x23333 in 16.16), with the sRGB profile at `file`.
    pub fn standard(file: Vec<u16>) -> Self {
        Self { kind: LCS_SRGB, intent: 4, endpoints: vec![0; 36], gamma: [0x2_3333; 3], file }
    }
}

/// The state of GDI's less used corners, a process's.
#[derive(Debug, Default)]
pub struct GdiMore {
    /// The colour spaces by handle: CreateColorSpace's and the default.
    pub color_spaces: HashMap<u32, ColorSpace>,
    /// The default colour space's handle (0: not asked for yet).
    pub default_space: u32,
    /// The colour profiles OpenColorProfile opened, by handle.
    pub profiles: HashMap<u32, Vec<u8>>,
    /// SetDeviceGammaRamp's ramp: 3 * 256 values (none: the straight one).
    pub gamma: Option<Vec<u16>>,
    /// The open adapter handles D3DKMT gave, each with its adapter's index
    /// in DXGI's list.
    pub adapters: Vec<(u32, u32)>,
    /// How many adapter handles were given.
    pub adapters_made: u32,
}

/// The most rows OTW makes a polygon's region of (Windows made one of
/// 1,048,576 rows; OTW keeps a span for every row while it builds one).
pub const MOST_POLYGON_ROWS: i64 = 1 << 21;

/// A polygon's points as CreatePolygonRgn and CreatePolyPolygonRgn take
/// them (gui2261.c "edge", #2261): GDI keeps 28 bits of a coordinate, so
/// 1 << 28 is 0 and 0x7FFFFFFF is -1; a coordinate at or past the 27th
/// bit either way makes no region (None), nor does a polygon taller than
/// OTW's [`MOST_POLYGON_ROWS`].
pub fn region_points(points: &[(i32, i32)]) -> Option<Vec<(i32, i32)>> {
    const EDGE: i32 = (1 << 27) - 1;
    let kept = |v: i32| v.wrapping_shl(4) >> 4;
    let points: Vec<(i32, i32)> = points.iter().map(|&(x, y)| (kept(x), kept(y))).collect();
    if points.iter().any(|&(x, y)| x.abs() >= EDGE || y.abs() >= EDGE) {
        return None;
    }
    let rows = points.iter().map(|p| i64::from(p.1));
    let tall = rows.clone().max().unwrap_or(0) - rows.min().unwrap_or(0);
    (tall <= MOST_POLYGON_ROWS).then_some(points)
}

impl GdiState {
    /// A new colour space's handle.
    pub fn insert_color_space(&mut self, space: ColorSpace) -> u32 {
        let handle = self.alloc();
        self.more.color_spaces.insert(handle, space);
        handle
    }

    pub fn insert_profile(&mut self, data: Vec<u8>) -> u32 {
        let handle = self.alloc();
        self.more.profiles.insert(handle, data);
        handle
    }
}
