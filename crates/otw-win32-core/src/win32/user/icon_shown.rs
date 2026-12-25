//! Icons as OTW itself shows them (#2111): a window's caption and an MDI
//! child's system menu button in its frame's menu bar, the taskbar, Alt+Tab
//! and the dock (through [`of_window`]), an SS_ICON static (a dialog's
//! icon, STM_SETICON) and a BS_ICON button. Where OTW keeps an icon's
//! planes ([`super::icon_planes`]) they draw as DrawIconEx's DI_NORMAL
//! does: where the AND mask is 1 what is under XOR the colour shows, a
//! monochrome icon's inverted pixels invert it, a 32-bit icon's alpha is
//! blended (its soft edge). Without planes, by its image (each pixel
//! shown or not).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use super::icon_planes::{self, IconPlanes, DI_NORMAL};
use super::Painter;
use crate::win32::gfx::Rgb;
use crate::win32::icon::{self, IconImage};
use crate::win32::{ApiContext, GuestMemory, SharedState};

/// An icon image as a place shows it: its pixels (what its size and the
/// shell's smoothing read) and, where OTW keeps them, its planes, the
/// image's size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub image: IconImage,
    pub planes: Option<Arc<IconPlanes>>,
}

impl From<IconImage> for Shown {
    fn from(image: IconImage) -> Shown {
        Shown { image, planes: None }
    }
}

impl Shown {
    /// `image` with `planes` made its size.
    pub fn with_planes(image: IconImage, planes: Option<Arc<IconPlanes>>) -> Shown {
        let planes = planes.map(|planes| if (planes.width, planes.height) == (image.width, image.height) { planes } else { Arc::new(planes.scaled(image.width, image.height)) });
        Shown { image, planes }
    }

    /// It `size` pixels square (nearest neighbour), planes and all.
    pub fn scaled(&self, size: i32) -> Shown {
        Shown::with_planes(icon::scale(&self.image, size), self.planes.clone())
    }

    /// What its pixel (x, y) draws over `under` (0x00RRGGBB); None: it
    /// leaves `under` as it is.
    pub fn over(&self, x: i32, y: i32, under: Rgb) -> Option<Rgb> {
        let (w, h) = (self.image.width.max(1), self.image.height.max(1));
        match &self.planes {
            Some(planes) => Some(planes.pixel(x * planes.width / w, y * planes.height / h, under & 0xFF_FFFF, DI_NORMAL)),
            None => self.image.pixels.get((y * w + x) as usize).copied().flatten(),
        }
    }
}

/// A top-level window's own icon as [`icon::of_window`] gives it, small
/// (16 pixels) and large (32), with the planes of the handles it came
/// from.
pub fn of_window(shared: &SharedState, window: &crate::win32::GuestWindow) -> Option<(Shown, Shown)> {
    let (small_image, large_image) = icon::of_window(&shared.gui, window)?;
    let (small, large) = icon::window_icon_handles(&shared.gui, window)?;
    let small = Shown::with_planes(small_image, icon_planes::planes_in(shared, small, true));
    let large = Shown::with_planes(large_image, icon_planes::planes_in(shared, large, false));
    Some((small, large))
}

/// Draw `shown` at its own size with its top-left at (x, y).
pub fn paint(p: &mut Painter<'_>, shown: &Shown, x: i32, y: i32) {
    for iy in 0..shown.image.height {
        for ix in 0..shown.image.width {
            let under = if shown.planes.is_some() { p.under(x + ix, y + iy) } else { 0 };
            if let Some(rgb) = shown.over(ix, iy, under) {
                p.pixel(x + ix, y + iy, rgb);
            }
        }
    }
}

/// Draw icon `handle` at (x, y) of DC `hdc` `size` wide and high by its
/// planes, as DrawIconEx's DI_NORMAL: false when it has none (or is
/// `disabled`, drawn greyed from its image).
#[allow(clippy::too_many_arguments)]
pub fn draw_by_planes(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, handle: u32, size: (i32, i32), disabled: bool) -> bool {
    !disabled && icon_planes::draw_icon(ctx, memory, hdc, x, y, handle, size, DI_NORMAL)
}
