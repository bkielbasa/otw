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
    pub images: Vec<ListImage>,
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
    /// The colours its images have, for a list of 8 bits a pixel or fewer
    /// (`ILC_COLOR`, `ILC_COLOR4` or `ILC_COLOR8`; ordinal 390 changes
    /// them and recolours every image by its kept indices, #2564).
    pub table: Option<Vec<Rgb>>,
    /// Whether the colour table was set by the program (ordinal 390) or
    /// taken from a DIB section or stream.
    pub custom_table: bool,
}

/// `ILC_MIRROR`: the list's images are drawn unreflected on a mirrored
/// DC.
pub const ILC_MIRROR: u32 = 0x2000;

/// `CLR_NONE`.
pub const CLR_NONE: u32 = 0xFFFF_FFFF;

/// Whether `flags & 0xFE` is a colour depth `ImageList_Create` accepts
/// (measured, `il2564.c`, run 53270603038).
pub fn valid_depth(flags: u32) -> bool {
    matches!(flags & 0xFE, 0 | 4 | 8 | 0x10 | 0x18 | 0x20 | 0xFE)
}

/// Whether `ImageList_Create` accepts `flags` in this version of comctl32
/// (`cc2263.c` "image", run 52385457310; `il2564.c`, run 53270603038):
/// version 5 accepts `0x0001 | 0x0100 | 0x0800 | 0x2000` beside the depth,
/// version 6 adds `0x8000 | 0x10000 | 0x20000 | 0x40000`.
pub fn valid_flags(flags: u32, comctl6: bool) -> bool {
    const V5_BITS: u32 = 0x0000_2901;
    const V6_BITS: u32 = V5_BITS | 0x0007_8000;
    let allowed = if comctl6 { V6_BITS } else { V5_BITS };
    valid_depth(flags) && (flags & !0xFE & !allowed) == 0
}

fn default_table_for(flags: u32) -> Option<Vec<Rgb>> {
    let bits = crate::win32::imagelist_stream::depth(flags);
    (bits <= 8).then(|| crate::win32::imagelist_stream::default_table(1 << bits))
}

impl Default for ImageList {
    fn default() -> Self {
        Self { width: 0, height: 0, images: Vec::new(), flags: 0, initial: 0, grow: 4, max: 1, background: CLR_NONE, overlays: [-1; 4], table: None, custom_table: false }
    }
}

impl ImageList {
    /// A list as `ImageList_Create(cx, cy, flags, initial, grow)` makes it.
    pub fn new(width: i32, height: i32, flags: u32, initial: u32, grow: u32) -> Self {
        let initial = initial.min(0xFFFF);
        let grow = (grow.max(1).min(256) + 3) & !3;
        Self { width, height, flags, initial, grow, max: initial + 1, table: default_table_for(flags), ..Self::default() }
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
    pub fn push<I: Into<ListImage>>(&mut self, images: Vec<I>) -> usize {
        self.reserve(images.len());
        let first = self.images.len();
        self.images.extend(images.into_iter().map(Into::into));
        for index in first..self.images.len() {
            self.match_table(index);
        }
        first
    }

    /// Image `index` put in the list: in an indexed list (`<= 8` bits)
    /// each pixel keeps its nearest palette index and takes that entry's
    /// colour.
    pub fn put(&mut self, index: usize, image: ListImage) {
        self.images[index] = image;
        self.match_table(index);
    }

    fn match_table(&mut self, index: usize) {
        let Some(table) = self.table.as_deref().filter(|table| !table.is_empty()) else {
            self.images[index].indices = None;
            return;
        };
        let mut indices = Vec::with_capacity(self.images[index].image.pixels.len());
        for pixel in &mut self.images[index].image.pixels {
            match pixel {
                Some(colour) => {
                    let at = crate::win32::imagelist_stream::nearest(table, *colour);
                    *colour = table[at];
                    indices.push(at as u8);
                }
                None => indices.push(0),
            }
        }
        self.images[index].indices = Some(indices);
    }

    /// Update `entries` in the colour table starting at `first` and
    /// recolour every image already in the list by its kept indices.
    pub fn set_color_table(&mut self, first: usize, entries: &[Rgb]) {
        let bits = crate::win32::imagelist_stream::depth(self.flags);
        if bits > 8 {
            return;
        }
        let size = 1usize << bits;
        let table = self.table.get_or_insert_with(|| crate::win32::imagelist_stream::default_table(size));
        let end = (first + entries.len()).min(table.len());
        if first < end {
            table[first..end].copy_from_slice(&entries[..end - first]);
        }
        self.custom_table = true;
        for image in &mut self.images {
            if let Some(indices) = &image.indices {
                for (pixel, &at) in image.image.pixels.iter_mut().zip(indices) {
                    if let Some(colour) = pixel {
                        *colour = table.get(at as usize).copied().unwrap_or(0);
                    }
                }
            }
        }
    }

    /// Take a source DIB section's colour table when adding the first
    /// bitmap to an empty indexed list before ordinal 390 (`il2564.c`).
    pub fn adopt_dib_table(&mut self, colors: &[Rgb]) {
        if !self.images.is_empty() || self.custom_table || colors.is_empty() {
            return;
        }
        if let Some(table) = &mut self.table {
            let n = colors.len().min(table.len());
            table[..n].copy_from_slice(&colors[..n]);
            self.custom_table = true;
        }
    }

    /// Resize the list's icon dimensions and clear its images: version 6
    /// resets an indexed list's colour table to the default, version 5
    /// keeps it (`il2564.c`).
    pub fn set_icon_size(&mut self, width: i32, height: i32, comctl6: bool) {
        self.width = width;
        self.height = height;
        self.images.clear();
        self.max = self.initial + 1;
        if comctl6 {
            self.table = default_table_for(self.flags);
            self.custom_table = false;
        }
    }

    /// A duplicate of the list as `ImageList_Duplicate` makes it: version
    /// 6 blits into a fresh default colour table, version 5 keeps the
    /// custom table and indices (`il2564.c`).
    pub fn duplicated(&self, comctl6: bool) -> Self {
        let mut copy = self.clone();
        if comctl6 && copy.table.is_some() && copy.custom_table {
            copy.table = default_table_for(copy.flags);
            copy.custom_table = false;
            let max = copy.max;
            let images: Vec<ListImage> = std::mem::take(&mut copy.images)
                .into_iter()
                .map(|mut img| {
                    img.indices = None;
                    img
                })
                .collect();
            copy.push(images);
            copy.max = max;
        }
        copy
    }

    /// The list is 32-bit (ILC_COLOR32).
    pub fn deep(&self) -> bool {
        self.flags & 0xFE == ILC_COLOR32
    }

    /// Remove every image: room for `grow` stays.
    pub fn clear(&mut self) {
        self.images.clear();
        self.max = self.grow;
    }

    /// A blank (see-through) image of the list's size.
    pub fn blank(&self) -> ListImage {
        let area = self.width.max(0) as usize * self.height.max(0) as usize;
        let mut img: ListImage = IconImage { width: self.width, height: self.height, pixels: vec![None; area] }.into();
        if self.table.is_some() {
            img.indices = Some(vec![0; area]);
        }
        img
    }

    /// An opaque image of index 0 (`ImageList_SetImageCount` on a list
    /// without `ILC_MASK` or 32-bit alpha).
    pub fn opaque_zero(&self) -> ListImage {
        let area = self.width.max(0) as usize * self.height.max(0) as usize;
        let zero = self.table.as_ref().and_then(|t| t.first().copied()).unwrap_or(0);
        let mut img: ListImage = IconImage { width: self.width, height: self.height, pixels: vec![Some(zero); area] }.into();
        if self.table.is_some() {
            img.indices = Some(vec![0; area]);
        }
        img
    }
}

/// A process's image lists, by handle (in its state: `SharedState::ext`).
pub type ImageLists = HashMap<u32, ImageList>;

/// The most pixels an image list's images have in all: 16 Mi. Its
/// image size and count are the program's (a count of 4 Gi, or images of
/// 64 Ki a side, were made at once, #350).
const IMAGE_LIST_PIXELS: usize = 16 << 20;

/// Whether `count` images of `width` by `height` may be kept.
pub(super) fn images_fit(width: i32, height: i32, count: usize) -> bool {
    let area = width.max(0) as usize * height.max(0) as usize;
    area.max(1).checked_mul(count).is_some_and(|n| n <= IMAGE_LIST_PIXELS) && area <= IMAGE_LIST_PIXELS
}

pub(super) fn new_image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, width: i32, height: i32) -> u32 {
    add_image_list(ctx, memory, ImageList::new(width, height, ILC_COLOR32 | ILC_MASK, 0, 4))
}

/// Give `list` a handle, its IImageList object's address
/// (`imagelist_com`; 0 if its images could not be kept).
pub fn add_image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: ImageList) -> u32 {
    if !images_fit(list.width, list.height, list.images.len().max(1)) {
        return 0;
    }
    let handle = super::imagelist_com::new_object(ctx, memory);
    if handle != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(handle, list);
    }
    handle
}

pub(super) const CLR_DEFAULT: u32 = 0xFF00_0000;
pub(super) const ILC_MASK: u32 = 0x1;
pub(super) const ILC_COLOR32: u32 = 0x20;
/// ILC_COLORDDB: a list of the screen's depth, its images copied as they are.
const ILC_COLORDDB: u32 = 0xFE;

/// A list of `bitmap` cut into images `cx` wide, `key` the see-through
/// colour (CLR_NONE: none; CLR_DEFAULT: the top left pixel's); 0 when it
/// is no bitmap.
pub(super) fn list_of_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, bitmap: u32, cx: i32, grow: u32, key: u32) -> u32 {
    let Some(colour) = gdi::bitmap_pixels(ctx, memory, bitmap) else { return 0 };
    let transparent = match key {
        CLR_NONE => None,
        CLR_DEFAULT => colour.get(0, 0),
        other => Some(other & 0xFF_FFFF),
    };
    let mask = if key == CLR_NONE { 0 } else { ILC_MASK };
    let mut list = ImageList::new(cx, colour.height, ILC_COLOR32 | mask, 0, grow);
    let images = split(&list, &colour, None, transparent);
    list.push(images);
    add_image_list(ctx, memory, list)
}

/// ImageList_LoadImageW/A(instance, name, cx, grow, mask colour, type,
/// LR_ flags), as documented: a bitmap resource cut into images `cx`
/// wide and as high as the bitmap (CLR_NONE: no mask; CLR_DEFAULT: the
/// top left pixel's colour is see-through, as any other colour given is);
/// an icon or cursor resource, one image `cx` a side. (WinSCP loads its
/// toolbar and other images with it, #1850.)
pub(super) fn load_image_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> u32 {
    let (instance, name, cx, grow, key, kind, flags) = (args[0], args[1], args[2] as i32, args[3], args[4], args[5], args[6]);
    let load = if wide { "LoadImageW" } else { "LoadImageA" };
    let user32 = |memory: &mut dyn GuestMemory, function: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(function.into()), args, 0).map_or(0, |outcome| outcome.value)
    };
    match kind {
        // IMAGE_BITMAP
        0 => {
            let bitmap = user32(memory, load, &[instance, name, 0, 0, 0, flags]);
            let list = list_of_bitmap(ctx, memory, bitmap, cx, grow, key);
            let _ = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName("DeleteObject".into()), &[bitmap], 0);
            list
        }
        // IMAGE_ICON, IMAGE_CURSOR
        1 | 2 => {
            let icon = user32(memory, load, &[instance, name, kind, cx as u32, cx as u32, flags]);
            let Some(image) = icon_image(ctx, icon, cx) else { return 0 };
            let mut list = ImageList::new(cx, cx, ILC_COLOR32 | ILC_MASK, 1, grow);
            list.push(vec![image]);
            add_image_list(ctx, memory, list)
        }
        _ => 0,
    }
}

/// Whether comctl32 6 keeps `argb`'s alpha (0xAARRGGBB; `Surface::alpha`,
/// which a 32-bit DIB section's surface has whatever its
/// `bits_per_pixel`): any alpha set.
fn has_alpha(argb: &Surface, comctl6: bool) -> bool {
    comctl6 && argb.alpha && argb.pixels.iter().any(|p| p >> 24 != 0)
}

/// comctl32 6's ILC_COLOR32 list given a 32-bit bitmap with any alpha set:
/// the images keep it, premultiplied, and are drawn by it whatever the
/// mask or colour key, which the list keeps as its mask (measured,
/// il2096.c and il2105.c: Total Commander's path header buttons, their
/// transparent colour at alpha 0, #2096; #2105). `mask` and `key` as
/// [`split`] takes them. None: the images are cut as [`split`] cuts them
/// (comctl32 5 leaves the alpha out, and a bitmap with no alpha set is
/// opaque).
pub(super) fn split_by_alpha(list: &ImageList, argb: &Surface, comctl6: bool, mask: Option<&Surface>, key: Option<Rgb>) -> Option<Vec<ListImage>> {
    if !list.deep() || !has_alpha(argb, comctl6) {
        return None;
    }
    let (w, h) = (list.width.max(1), list.height.max(1));
    let count = (argb.width / w).max(if argb.width > 0 { 1 } else { 0 });
    let masked = list.flags & ILC_MASK != 0;
    Some(
        (0..count)
            .map(|index| {
                let points = || (0..h).flat_map(|y| (0..w).map(move |x| (index * w + x, y)));
                let pixels = points().map(|(x, y)| super::list_image::premultiplied(argb.get(x, y).unwrap_or(0))).collect();
                let hidden = |(x, y): (i32, i32)| match (mask, key) {
                    (Some(mask), _) => mask.get(x, y).is_some_and(|m| m & 0xFF_FFFF != 0),
                    (None, Some(key)) => argb.get(x, y).is_some_and(|p| p & 0xFF_FFFF == key),
                    _ => false,
                };
                let mask = points().map(|point| masked && hidden(point)).collect();
                ListImage::with_alpha(w, h, pixels, mask)
            })
            .collect(),
    )
}

/// comctl32 6's list of fewer bits given a 32-bit bitmap with any alpha
/// set: its pixels blended by their alpha over white, opaque (measured,
/// il2105.c: 0x80402010 is kept as 0x9F8F87, alpha 0 white). The mask or
/// colour key decides as they do without alpha, the key by the bitmap's
/// own colours. None: kept as they are, as an ILC_COLORDDB list keeps
/// every bitmap, the alpha not looked at (measured, ilddb2003.c: Lazarus's
/// TBitBtn paints a glyph with alpha and a caption of alpha 0 into one
/// bitmap; blended, the black caption was white, #2003).
pub(super) fn over_white(list: &ImageList, argb: &Surface, comctl6: bool) -> Option<Surface> {
    if list.deep() || list.flags & ILC_COLORDDB == ILC_COLORDDB || !has_alpha(argb, comctl6) {
        return None;
    }
    let mut flat = argb.clone();
    flat.alpha = false;
    flat.pixels.iter_mut().for_each(|p| *p = super::list_image::over(super::list_image::premultiplied(*p) & 0xFF_FFFF, *p >> 24, 0xFF_FFFF));
    Some(flat)
}

/// `images` cut from a bitmap by [`split`] with their shown pixels'
/// colours from `flat` (the same bitmap's [`over_white`]).
pub(super) fn repainted(list: &ImageList, images: Vec<IconImage>, flat: &Surface) -> Vec<IconImage> {
    let w = list.width.max(1);
    images
        .into_iter()
        .enumerate()
        .map(|(index, mut image)| {
            for (at, pixel) in image.pixels.iter_mut().enumerate() {
                let (x, y) = (index as i32 * w + at as i32 % w, at as i32 / w);
                if pixel.is_some() {
                    *pixel = Some(flat.get(x, y).unwrap_or(0) & 0xFF_FFFF);
                }
            }
            image
        })
        .collect()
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
