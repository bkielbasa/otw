//! Image lists: their images, masks and budget.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Image lists ─────────────────────────────────────────────────────────

/// An image list: equal-sized images with transparency (`None` pixels).
#[derive(Clone, Debug)]
pub struct ImageList {
    pub width: i32,
    pub height: i32,
    pub images: Vec<IconImage>,
    /// `ILC_*` flags it was made with (`ILC_MASK`, the colour depth).
    pub flags: u32,
    /// The images it was made room for (`ImageList_Create`'s `cInitial`).
    pub initial: u32,
    /// How many images' room it grows by, rounded up to 4 as Windows
    /// does (`cGrow`).
    pub grow: u32,
    /// The images it has room for (`cMaxImage`), grown as Windows grows
    /// it: an image list stream records it and sizes its bitmaps by it.
    pub max: u32,
    /// Its background colour (`CLR_NONE`: none).
    pub background: u32,
    /// The images overlays 1 to 4 are (-1: none).
    pub overlays: [i16; 4],
}

/// `ILC_MIRROR`: the list's images are drawn unreflected on a mirrored
/// DC.
pub const ILC_MIRROR: u32 = 0x2000;

/// An image turned round left to right.
pub fn reflected(image: &IconImage) -> IconImage {
    let mut pixels = image.pixels.clone();
    for row in pixels.chunks_mut(image.width.max(1) as usize) {
        row.reverse();
    }
    IconImage { pixels, ..image.clone() }
}

/// `CLR_NONE`.
pub const CLR_NONE: u32 = 0xFFFF_FFFF;

impl Default for ImageList {
    fn default() -> Self {
        Self { width: 0, height: 0, images: Vec::new(), flags: 0, initial: 0, grow: 4, max: 1, background: CLR_NONE, overlays: [-1; 4] }
    }
}

impl ImageList {
    /// A list as `ImageList_Create(cx, cy, flags, initial, grow)` makes it.
    pub fn new(width: i32, height: i32, flags: u32, initial: u32, grow: u32) -> Self {
        let initial = initial.min(0xFFFF);
        let grow = (grow.max(1).min(256) + 3) & !3;
        Self { width, height, flags, initial, grow, max: initial + 1, ..Self::default() }
    }

    /// Make room for `adding` more images, as Windows grows its bitmaps:
    /// when they would reach `max`, by `max(adding, grow)` and one more.
    pub fn reserve(&mut self, adding: usize) {
        let adding = adding.min(u32::MAX as usize / 4) as u32;
        let count = self.images.len().min(u32::MAX as usize / 4) as u32;
        if count + adding >= self.max {
            self.max = self.max.saturating_add(adding.max(self.grow)).saturating_add(1);
        }
    }

    /// Add images at the end: the index of the first.
    pub fn push(&mut self, images: Vec<IconImage>) -> usize {
        self.reserve(images.len());
        let first = self.images.len();
        self.images.extend(images);
        first
    }

    /// Remove every image: room for `grow` stays.
    pub fn clear(&mut self) {
        self.images.clear();
        self.max = self.grow;
    }

    /// A blank (see-through) image of the list's size.
    pub fn blank(&self) -> IconImage {
        IconImage { width: self.width, height: self.height, pixels: vec![None; self.width.max(0) as usize * self.height.max(0) as usize] }
    }
}

/// A process's image lists, by handle (in its state: `SharedState::ext`).
pub type ImageLists = HashMap<u32, ImageList>;

/// Image list handles share the GDI handle space but live here.
const IMAGE_LIST_BASE: u32 = 0x00A1_0000;

/// The most pixels an image list's images have in all: 16 Mi. Its
/// image size and count are the program's (a count of 4 Gi, or images of
/// 64 Ki a side, were made at once, #350).
const IMAGE_LIST_PIXELS: usize = 16 << 20;

/// Whether `count` images of `width` by `height` may be kept.
pub(super) fn images_fit(width: i32, height: i32, count: usize) -> bool {
    let area = width.max(0) as usize * height.max(0) as usize;
    area.max(1).checked_mul(count).is_some_and(|n| n <= IMAGE_LIST_PIXELS) && area <= IMAGE_LIST_PIXELS
}

pub(super) fn new_image_list(ctx: &ApiContext, width: i32, height: i32) -> u32 {
    add_image_list(ctx, ImageList::new(width, height, 0, 0, 4))
}

/// Give `list` a handle (0 if its images could not be kept).
pub fn add_image_list(ctx: &ApiContext, list: ImageList) -> u32 {
    if !images_fit(list.width, list.height, list.images.len().max(1)) {
        return 0;
    }
    let mut shared = ctx.shared.borrow_mut();
    let handle = IMAGE_LIST_BASE + shared.alloc_handle();
    shared.ext.get_mut::<ImageLists>().insert(handle, list);
    handle
}

/// Cut a bitmap into images of the list's size; `transparent` is the colour
/// shown as see-through, or the mask bitmap decides.
pub(super) fn split(list: &ImageList, colour: &Surface, mask: Option<&Surface>, transparent: Option<Rgb>) -> Vec<IconImage> {
    let (w, h) = (list.width.max(1), list.height.max(1));
    let count = (colour.width / w).max(if colour.width > 0 { 1 } else { 0 });
    (0..count)
        .map(|index| {
            let mut pixels = Vec::with_capacity((w * h) as usize);
            for y in 0..h {
                for x in 0..w {
                    let sx = index * w + x;
                    let value = colour.get(sx, y).unwrap_or(0);
                    let hidden = match (mask, transparent) {
                        (Some(mask), _) => mask.get(sx, y).is_some_and(|m| m & 0xFF_FFFF != 0),
                        (None, Some(key)) => value == key,
                        _ => false,
                    };
                    pixels.push((!hidden).then_some(value));
                }
            }
            IconImage { width: w, height: h, pixels }
        })
        .collect()
}
