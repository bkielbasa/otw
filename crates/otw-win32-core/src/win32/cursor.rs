//! The mouse pointer's shapes: the system cursors (`LoadCursor(NULL,
//! IDC_*)`), their handles, the shape each non-client hit-test code shows
//! (as `DefWindowProc` gives on WM_SETCURSOR), and the frames' resize
//! borders the shell and USER share. The desktop draws the shape itself
//! (software cursor), from the images here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::Rect;
use std::sync::Arc;

/// A shape the pointer can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Arrow,
    IBeam,
    Wait,
    Cross,
    UpArrow,
    /// ⤡: the top-left and bottom-right corners.
    SizeNwse,
    /// ⤢: the top-right and bottom-left corners.
    SizeNesw,
    /// ↔: the left and right edges.
    SizeWe,
    /// ↕: the top and bottom edges.
    SizeNs,
    SizeAll,
    No,
    Hand,
    AppStarting,
    Help,
    /// OLE's drag and drop cursors (DoDragDrop's default feedback): the
    /// arrow with a page, for a drop that moves, copies (with a plus) or
    /// links (with a bent arrow). `No` says nothing would be dropped.
    DragMove,
    DragCopy,
    DragLink,
    /// No pointer (`SetCursor(NULL)`, or ShowCursor's count below zero).
    Hidden,
}

/// The `IDC_*` (and `OCR_*`) numbers of the system cursors.
pub const IDC_ARROW: u32 = 32512;
pub const IDC_IBEAM: u32 = 32513;
pub const IDC_WAIT: u32 = 32514;
pub const IDC_CROSS: u32 = 32515;
pub const IDC_UPARROW: u32 = 32516;
pub const IDC_SIZE: u32 = 32640;
pub const IDC_ICON: u32 = 32641;
pub const IDC_SIZENWSE: u32 = 32642;
pub const IDC_SIZENESW: u32 = 32643;
pub const IDC_SIZEWE: u32 = 32644;
pub const IDC_SIZENS: u32 = 32645;
pub const IDC_SIZEALL: u32 = 32646;
pub const IDC_NO: u32 = 32648;
pub const IDC_HAND: u32 = 32649;
pub const IDC_APPSTARTING: u32 = 32650;
pub const IDC_HELP: u32 = 32651;

/// OLE's own cursors (ole32's resources, not `IDC_*` numbers): their ids
/// in the low word of a system cursor's handle.
const DRAG_MOVE_ID: u32 = 0x0D01;
const DRAG_COPY_ID: u32 = 0x0D02;
const DRAG_LINK_ID: u32 = 0x0D03;

/// System cursors' handles: this base with the IDC number in the low word
/// (the same handle each time, as Windows' shared cursors are).
const SYSTEM_BASE: u32 = 0x00C3_0000;

impl Shape {
    /// The system cursor an `IDC_*` number names.
    pub fn from_id(id: u32) -> Option<Shape> {
        Some(match id {
            IDC_ARROW | IDC_ICON => Shape::Arrow,
            IDC_IBEAM => Shape::IBeam,
            IDC_WAIT => Shape::Wait,
            IDC_CROSS => Shape::Cross,
            IDC_UPARROW => Shape::UpArrow,
            IDC_SIZENWSE => Shape::SizeNwse,
            IDC_SIZENESW => Shape::SizeNesw,
            IDC_SIZEWE => Shape::SizeWe,
            IDC_SIZENS => Shape::SizeNs,
            IDC_SIZE | IDC_SIZEALL => Shape::SizeAll,
            IDC_NO => Shape::No,
            IDC_HAND => Shape::Hand,
            IDC_APPSTARTING => Shape::AppStarting,
            IDC_HELP => Shape::Help,
            _ => return None,
        })
    }

    fn id(self) -> u32 {
        match self {
            Shape::Arrow | Shape::Hidden => IDC_ARROW,
            Shape::IBeam => IDC_IBEAM,
            Shape::Wait => IDC_WAIT,
            Shape::Cross => IDC_CROSS,
            Shape::UpArrow => IDC_UPARROW,
            Shape::SizeNwse => IDC_SIZENWSE,
            Shape::SizeNesw => IDC_SIZENESW,
            Shape::SizeWe => IDC_SIZEWE,
            Shape::SizeNs => IDC_SIZENS,
            Shape::SizeAll => IDC_SIZEALL,
            Shape::No => IDC_NO,
            Shape::Hand => IDC_HAND,
            Shape::AppStarting => IDC_APPSTARTING,
            Shape::Help => IDC_HELP,
            Shape::DragMove => DRAG_MOVE_ID,
            Shape::DragCopy => DRAG_COPY_ID,
            Shape::DragLink => DRAG_LINK_ID,
        }
    }

    /// The shared handle of this system cursor.
    pub fn handle(self) -> u32 {
        SYSTEM_BASE | self.id()
    }

    /// The shape a cursor handle shows: a system cursor's own, none for
    /// NULL; a program's own cursors (from its resources or made) show
    /// as the arrow.
    pub fn of_handle(handle: u32) -> Shape {
        if handle == 0 {
            return Shape::Hidden;
        }
        if handle & 0xFFFF_0000 == SYSTEM_BASE {
            if let Some(shape) = Shape::from_id(handle & 0xFFFF) {
                return shape;
            }
            match handle & 0xFFFF {
                DRAG_MOVE_ID => return Shape::DragMove,
                DRAG_COPY_ID => return Shape::DragCopy,
                DRAG_LINK_ID => return Shape::DragLink,
                _ => {}
            }
        }
        Shape::Arrow
    }

    /// The cursor `DefWindowProc` sets on WM_SETCURSOR for a non-client
    /// hit-test code (HTLEFT and so on): the arrow for the others
    /// (HTCAPTION, HTERROR...); None for the client area (the class's
    /// cursor).
    pub fn for_hit_test(hit: i32) -> Option<Shape> {
        use crate::win32::user::*;
        Some(match hit {
            HTLEFT | HTRIGHT => Shape::SizeWe,
            HTTOP | HTBOTTOM => Shape::SizeNs,
            HTTOPLEFT | HTBOTTOMRIGHT => Shape::SizeNwse,
            HTTOPRIGHT | HTBOTTOMLEFT => Shape::SizeNesw,
            HTCLIENT => return None,
            _ => Shape::Arrow,
        })
    }

    /// The image, None when hidden.
    pub fn image(self) -> Option<&'static Image> {
        Some(match self {
            Shape::Hidden => return None,
            Shape::Arrow | Shape::AppStarting | Shape::Help => &ARROW,
            Shape::IBeam => &IBEAM,
            Shape::Wait => &WAIT,
            Shape::Cross => &CROSS,
            Shape::UpArrow => &UP_ARROW,
            Shape::SizeNwse => &SIZE_NWSE,
            Shape::SizeNesw => &SIZE_NESW,
            Shape::SizeWe => &SIZE_WE,
            Shape::SizeNs => &SIZE_NS,
            Shape::SizeAll => &SIZE_ALL,
            Shape::No => &NO,
            Shape::Hand => &HAND,
            Shape::DragMove => &DRAG_MOVE,
            Shape::DragCopy => &DRAG_COPY,
            Shape::DragLink => &DRAG_LINK,
        })
    }

    /// The screen area (x0, y0, x1, y1) the pointer at `at` covers.
    pub fn bounds(self, at: (i32, i32)) -> (i32, i32, i32, i32) {
        let Some(image) = self.image() else {
            return (at.0, at.1, at.0, at.1);
        };
        let (w, h) = image.size();
        let (x, y) = (at.0 - image.hot.0, at.1 - image.hot.1);
        (x, y, x + w, y + h)
    }

    /// Draw the pointer with its hot spot at `at`: `put(x, y, colour)` for
    /// each of its pixels (0x00RRGGBB).
    pub fn draw(self, at: (i32, i32), mut put: impl FnMut(i32, i32, u32)) {
        let Some(image) = self.image() else {
            return;
        };
        for (dy, row) in image.rows.iter().enumerate() {
            for (dx, c) in row.bytes().enumerate() {
                let colour = match c {
                    b'X' => 0,
                    b'.' => 0x00FF_FFFF,
                    _ => continue,
                };
                put(at.0 - image.hot.0 + dx as i32, at.1 - image.hot.1 + dy as i32, colour);
            }
        }
    }
}

/// The pointer's shape a program shows: its SetCursor's, none while
/// ShowCursor's count is below zero.
pub fn program_shape(shared: &crate::win32::SharedState) -> Shape {
    shared.gui.shown.cursor()
}

/// A pointer image: rows of `X` (black), `.` (white) and spaces
/// (transparent), and the hot spot within them.
pub struct Image {
    pub hot: (i32, i32),
    pub rows: &'static [&'static str],
}

impl Image {
    pub fn size(&self) -> (i32, i32) {
        (self.rows.iter().map(|r| r.len()).max().unwrap_or(0) as i32, self.rows.len() as i32)
    }
}

/// A picture the pointer shows that is not one of the system shapes: a
/// program's own cursor (CreateIconIndirect, #666), or the image a drag
/// carries along under the pointer (IDragSourceHelper's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointerImage {
    pub width: i32,
    pub height: i32,
    /// The point of it that is at the pointer: a cursor's hot spot, the
    /// place in a drag image where it was picked up.
    pub hot: (i32, i32),
    /// Its pixels, rows top-down, 0xAARRGGBB with straight alpha.
    pub pixels: Vec<u32>,
}

/// `over` (0xAARRGGBB, straight alpha) over `under` (0x00RRGGBB).
pub fn blend(over: u32, under: u32) -> u32 {
    let alpha = over >> 24;
    match alpha {
        0 => under,
        255 => over & 0xFF_FFFF,
        _ => {
            let channel = |shift: u32| {
                let (o, u) = (over >> shift & 0xFF, under >> shift & 0xFF);
                ((o * alpha + u * (255 - alpha) + 127) / 255) << shift
            };
            channel(16) | channel(8) | channel(0)
        }
    }
}

impl PointerImage {
    /// The screen area (x0, y0, x1, y1) it covers with `hot` at `at`.
    pub fn bounds(&self, at: (i32, i32)) -> (i32, i32, i32, i32) {
        let (x, y) = (at.0 - self.hot.0, at.1 - self.hot.1);
        (x, y, x + self.width, y + self.height)
    }

    /// Draw it with `hot` at `at`, over what is there (`below(x, y)`,
    /// 0x00RRGGBB): `put(x, y, colour)` for each pixel not see-through.
    pub fn draw(&self, at: (i32, i32), below: impl Fn(i32, i32) -> u32, mut put: impl FnMut(i32, i32, u32)) {
        let (x0, y0, _, _) = self.bounds(at);
        for (index, &pixel) in self.pixels.iter().enumerate() {
            if pixel >> 24 == 0 || self.width <= 0 {
                continue;
            }
            let (x, y) = (x0 + index as i32 % self.width, y0 + index as i32 / self.width);
            put(x, y, blend(pixel, below(x, y)));
        }
    }

    /// Its pixel at screen point (x, y) with `hot` at `at`, if it covers it.
    pub fn pixel_at(&self, at: (i32, i32), x: i32, y: i32) -> Option<u32> {
        let (x0, y0, x1, y1) = self.bounds(at);
        if x < x0 || y < y0 || x >= x1 || y >= y1 {
            return None;
        }
        self.pixels.get(((y - y0) * self.width + (x - x0)) as usize).copied()
    }

    /// A cursor or icon made of a mask and a colour bitmap (ICONINFO), as
    /// Windows draws one: a colour bitmap with alpha (32 bits, any pixel's
    /// alpha set) by its alpha, premultiplied as Windows keeps it; else
    /// opaque where the AND mask is 0. Without a colour bitmap the mask is
    /// twice as tall, AND above XOR: 0/0 black, 0/1 white, 1/0
    /// see-through, 1/1 (the screen inverted) shown black. Pixels
    /// 0x00RRGGBB (0xAARRGGBB for a colour bitmap with alpha); a mask's
    /// set bits are white.
    pub fn from_icon(mask: (i32, i32, &[u32]), colour: Option<(i32, i32, &[u32], bool)>, hot: (i32, i32)) -> Option<PointerImage> {
        let (mw, mh, mask) = mask;
        let set = |x: i32, y: i32| mask.get((y * mw + x) as usize).is_some_and(|&p| p & 0xFF_FFFF != 0);
        let (width, height) = match colour {
            Some((w, h, _, _)) => (w, h),
            None => (mw, mh / 2),
        };
        if width <= 0 || height <= 0 || width > 512 || height > 512 {
            return None;
        }
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let pixel = match colour {
                    Some((_, _, colours, alpha)) => {
                        let c = colours.get((y * width + x) as usize).copied().unwrap_or(0);
                        if alpha {
                            unpremultiply(c)
                        } else if x < mw && y < mh && set(x, y) {
                            0
                        } else {
                            0xFF00_0000 | c & 0xFF_FFFF
                        }
                    }
                    None => match (set(x, y), set(x, y + height)) {
                        (true, false) => 0,
                        (false, true) => 0xFFFF_FFFF,
                        _ => 0xFF00_0000,
                    },
                };
                pixels.push(pixel);
            }
        }
        Some(PointerImage { width, height, hot, pixels })
    }

    /// A drag image (SHDRAGIMAGE): a bitmap with alpha (premultiplied, as
    /// Windows' drag images are) by it; else opaque but for the pixels of
    /// the colour key (0x00RRGGBB). `offset`: where the pointer is in it.
    pub fn drag_image(width: i32, height: i32, pixels: &[u32], alpha: bool, key: u32, offset: (i32, i32)) -> Option<PointerImage> {
        if width <= 0 || height <= 0 || width > 2048 || height > 2048 || pixels.len() < (width * height) as usize {
            return None;
        }
        let alpha = alpha && pixels.iter().any(|p| p >> 24 != 0);
        let pixels = pixels[..(width * height) as usize]
            .iter()
            .map(|&p| match alpha {
                true => unpremultiply(p),
                false if p & 0xFF_FFFF == key & 0xFF_FFFF => 0,
                false => 0xFF00_0000 | p & 0xFF_FFFF,
            })
            .collect();
        Some(PointerImage { width, height, hot: offset, pixels })
    }
}

/// A premultiplied 0xAARRGGBB pixel with straight alpha.
fn unpremultiply(pixel: u32) -> u32 {
    let alpha = pixel >> 24;
    if alpha == 0 || alpha == 255 {
        return if alpha == 0 { 0 } else { pixel };
    }
    let channel = |shift: u32| ((pixel >> shift & 0xFF) * 255 / alpha).min(255) << shift;
    alpha << 24 | channel(16) | channel(8) | channel(0)
}

/// What the pointer shows: a system shape or a program's own image, over
/// the image a drag carries (if any).
#[derive(Clone, Debug)]
pub struct Pointer {
    pub shape: Shape,
    /// The program's own cursor, shown in place of `shape`.
    pub image: Option<Arc<PointerImage>>,
    /// The drag image, under the pointer.
    pub drag: Option<Arc<PointerImage>>,
}

impl From<Shape> for Pointer {
    fn from(shape: Shape) -> Self {
        Pointer { shape, image: None, drag: None }
    }
}

impl PartialEq for Pointer {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: &Option<Arc<PointerImage>>, b: &Option<Arc<PointerImage>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.shape == other.shape && same(&self.image, &other.image) && same(&self.drag, &other.drag)
    }
}

impl Pointer {
    /// The screen area (x0, y0, x1, y1) it covers at `at`.
    pub fn bounds(&self, at: (i32, i32)) -> (i32, i32, i32, i32) {
        let mut parts = vec![match (&self.image, self.shape) {
            (_, Shape::Hidden) => (at.0, at.1, at.0, at.1),
            (Some(image), _) => image.bounds(at),
            (None, shape) => shape.bounds(at),
        }];
        if let Some(drag) = &self.drag {
            parts.push(drag.bounds(at));
        }
        parts.into_iter().filter(|b| b.0 < b.2 && b.1 < b.3).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))).unwrap_or((at.0, at.1, at.0, at.1))
    }

    /// Draw it at `at` over what is there (`below`, 0x00RRGGBB): the drag
    /// image, then the pointer over it.
    pub fn draw(&self, at: (i32, i32), below: impl Fn(i32, i32) -> u32, mut put: impl FnMut(i32, i32, u32)) {
        if let Some(drag) = &self.drag {
            drag.draw(at, &below, &mut put);
        }
        // (What the pointer's own image is blended over: the drag image.)
        let under = |x: i32, y: i32| {
            let b = below(x, y);
            self.drag.as_ref().and_then(|d| d.pixel_at(at, x, y)).map_or(b, |p| blend(p, b))
        };
        match (&self.image, self.shape) {
            (_, Shape::Hidden) => {}
            (Some(image), _) => image.draw(at, under, &mut put),
            (None, shape) => shape.draw(at, &mut put),
        }
    }
}

/// How far into a frame its resize border reaches, and how far along an
/// edge from a corner the corner's diagonal resize goes.
pub const BORDER: i32 = 4;
pub const CORNER: i32 = 16;

/// The resize border of a frame `rect` at a screen point: HTLEFT,
/// HTTOPRIGHT and so on, or None inside it (or outside the rectangle).
pub fn frame_hit(rect: Rect, x: i32, y: i32, border: i32, corner: i32) -> Option<i32> {
    use crate::win32::user::*;
    if !rect.contains(x, y) {
        return None;
    }
    let on_left = x < rect.left + border;
    let on_right = x >= rect.right - border;
    let on_top = y < rect.top + border;
    let on_bottom = y >= rect.bottom - border;
    if !(on_top || on_bottom || on_left || on_right) {
        return None;
    }
    let near_left = x < rect.left + corner;
    let near_right = x >= rect.right - corner;
    let near_top = y < rect.top + corner;
    let near_bottom = y >= rect.bottom - corner;
    Some(match (
        on_top || (near_top && (on_left || on_right)),
        on_bottom || (near_bottom && (on_left || on_right)),
        on_left || (near_left && (on_top || on_bottom)),
        on_right || (near_right && (on_top || on_bottom)),
    ) {
        (true, _, true, _) => HTTOPLEFT,
        (true, _, _, true) => HTTOPRIGHT,
        (_, true, true, _) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, _, _, _) => HTTOP,
        (_, true, _, _) => HTBOTTOM,
        (_, _, true, _) => HTLEFT,
        _ => HTRIGHT,
    })
}

/// `start` with the edges a resize border `hit` names moved by (dx, dy),
/// no smaller than `min` (width, height): the opposite edges stay.
pub fn resized(start: Rect, hit: i32, dx: i32, dy: i32, min: (i32, i32)) -> Rect {
    use crate::win32::user::*;
    let mut rect = start;
    if matches!(hit, HTLEFT | HTTOPLEFT | HTBOTTOMLEFT) {
        rect.left = (start.left + dx).min(start.right - min.0);
    }
    if matches!(hit, HTRIGHT | HTTOPRIGHT | HTBOTTOMRIGHT) {
        rect.right = (start.right + dx).max(start.left + min.0);
    }
    if matches!(hit, HTTOP | HTTOPLEFT | HTTOPRIGHT) {
        rect.top = (start.top + dy).min(start.bottom - min.1);
    }
    if matches!(hit, HTBOTTOM | HTBOTTOMLEFT | HTBOTTOMRIGHT) {
        rect.bottom = (start.bottom + dy).max(start.top + min.1);
    }
    rect
}

const ARROW: Image = Image { hot: (0, 0), rows: &[
    "X",
    "XX",
    "X.X",
    "X..X",
    "X...X",
    "X....X",
    "X.....X",
    "X......X",
    "X.......X",
    "X........X",
    "X.....XXXXX",
    "X..X..X",
    "X.X X..X",
    "XX  X..X",
    "X    X..X",
    "     XXX",
] };

const HAND: Image = Image { hot: (5, 0), rows: &[
    "     XX",
    "    X..X",
    "    X..X",
    "    X..X",
    "    X..X",
    "    X..XXX",
    "    X..X..XXX",
    "    X..X..X..XX",
    " XX X..X..X..X.X",
    "X..XX........X..X",
    "X...X...........X",
    " X..............X",
    "  X.............X",
    "  X............X",
    "   X...........X",
    "   X..........X",
    "    X.........X",
    "    X........X",
    "     X.......X",
    "     XXXXXXXXX",
] };

const SIZE_WE: Image = Image { hot: (10, 5), rows: &[
    "    ...       ...",
    "   ..X.       .X..",
    "  ..XX.       .XX..",
    " ..XXX.       .XXX..",
    "..XXXX.........XXXX..",
    ".XXXXXXXXXXXXXXXXXXX.",
    "..XXXX.........XXXX..",
    " ..XXX.       .XXX..",
    "  ..XX.       .XX..",
    "   ..X.       .X..",
    "    ...       ...",
] };
const SIZE_NS: Image = Image { hot: (5, 10), rows: &[
    "    ...",
    "   ..X..",
    "  ..XXX..",
    " ..XXXXX..",
    "..XXXXXXX..",
    ".XXXXXXXXX.",
    ".....X.....",
    "    .X.",
    "    .X.",
    "    .X.",
    "    .X.",
    "    .X.",
    "    .X.",
    "    .X.",
    ".....X.....",
    ".XXXXXXXXX.",
    "..XXXXXXX..",
    " ..XXXXX..",
    "  ..XXX..",
    "   ..X..",
    "    ...",
] };
const SIZE_NWSE: Image = Image { hot: (8, 8), rows: &[
    ".........",
    ".XXXXXXX.",
    ".XXXXXX..",
    ".XXXXX..",
    ".XXXXX..",
    ".XXXXXX..",
    ".XX..XXX..",
    ".X....XXX..",
    "...  ..XXX..  ...",
    "      ..XXX....X.",
    "       ..XXX..XX.",
    "        ..XXXXXX.",
    "         ..XXXXX.",
    "         ..XXXXX.",
    "        ..XXXXXX.",
    "        .XXXXXXX.",
    "        .........",
] };
const SIZE_NESW: Image = Image { hot: (8, 8), rows: &[
    "        .........",
    "        .XXXXXXX.",
    "        ..XXXXXX.",
    "         ..XXXXX.",
    "         ..XXXXX.",
    "        ..XXXXXX.",
    "       ..XXX..XX.",
    "      ..XXX....X.",
    "...  ..XXX..  ...",
    ".X....XXX..",
    ".XX..XXX..",
    ".XXXXXX..",
    ".XXXXX..",
    ".XXXXX..",
    ".XXXXXX..",
    ".XXXXXXX.",
    ".........",
] };
const SIZE_ALL: Image = Image { hot: (10, 10), rows: &[
    "         ...",
    "        ..X..",
    "       ..XXX..",
    "      ..XXXXX..",
    "     ..XXXXXXX..",
    "    ..XXXXXXXXX..",
    "   ..X....X....X..",
    "  ..XX.  .X.  .XX..",
    " ..XXX.  .X.  .XXX..",
    "..XXXX....X....XXXX..",
    ".XXXXXXXXXXXXXXXXXXX.",
    "..XXXX....X....XXXX..",
    " ..XXX.  .X.  .XXX..",
    "  ..XX.  .X.  .XX..",
    "   ..X....X....X..",
    "    ..XXXXXXXXX..",
    "     ..XXXXXXX..",
    "      ..XXXXX..",
    "       ..XXX..",
    "        ..X..",
    "         ...",
] };
const CROSS: Image = Image { hot: (10, 10), rows: &[
    "         ...",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    ".....................",
    ".XXXXXXXX. .XXXXXXXX.",
    ".....................",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         .X.",
    "         ...",
] };
const IBEAM: Image = Image { hot: (4, 9), rows: &[
    ".........",
    ".XXX.XXX.",
    "....X....",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "   .X.",
    "....X....",
    ".XXX.XXX.",
    ".........",
] };
// The arrow with a page under it (Windows' drag cursors); copy adds a
// plus beside the page, link a bent arrow.
const DRAG_MOVE: Image = Image { hot: (0, 0), rows: &[
    "X",
    "XX",
    "X.X",
    "X..X",
    "X...X",
    "X....X",
    "X.....X",
    "X......X",
    "X.......X",
    "X........X",
    "X.....XXXXX",
    "X..X..X",
    "X.X X..X",
    "XX  X..X",
    "X    X..X",
    "     XXX",
    "     X.X.X.X.X",
    "     .       .",
    "     X       X",
    "     .       .",
    "     X       X",
    "     .X.X.X.X.",
] };
const DRAG_COPY: Image = Image { hot: (0, 0), rows: &[
    "X",
    "XX",
    "X.X",
    "X..X",
    "X...X",
    "X....X",
    "X.....X",
    "X......X",
    "X.......X",
    "X........X",
    "X.....XXXXX",
    "X..X..X",
    "X.X X..X",
    "XX  X..X",
    "X    X..X",
    "     XXX",
    "     X.X.X.X.X",
    "     .       .  XXXXXXXXX",
    "     X       X  X...X...X",
    "     .       .  X...X...X",
    "     X       X  X.XXXXX.X",
    "     .X.X.X.X.  X...X...X",
    "                X...X...X",
    "                XXXXXXXXX",
] };
const DRAG_LINK: Image = Image { hot: (0, 0), rows: &[
    "X",
    "XX",
    "X.X",
    "X..X",
    "X...X",
    "X....X",
    "X.....X",
    "X......X",
    "X.......X",
    "X........X",
    "X.....XXXXX",
    "X..X..X",
    "X.X X..X",
    "XX  X..X",
    "X    X..X",
    "     XXX",
    "     X.X.X.X.X",
    "     .       .  XXXXXXXXX",
    "     X       X  X.......X",
    "     .       .  X..XXXX.X",
    "     X       X  X...XXX.X",
    "     .X.X.X.X.  X..X.XX.X",
    "                X.X....X",
    "                XXXXXXXXX",
] };
const NO: Image = Image { hot: (10, 10), rows: &[
    "       .......",
    "     ...XXXXX...",
    "   ...XXXXXXXXX...",
    "  ..XXXXXXXXXXXXX..",
    "  .XXXXXXXXXXXXXXX.",
    " ..XXXXX.....XXXXX..",
    " .XXXXXX..  ..XXXXX.",
    "..XXXXXXX..  ..XXXX..",
    ".XXXX..XXX..  ..XXXX.",
    ".XXXX...XXX..  .XXXX.",
    ".XXXX. ..XXX.. .XXXX.",
    ".XXXX.  ..XXX...XXXX.",
    ".XXXX..  ..XXX..XXXX.",
    "..XXXX..  ..XXXXXXX..",
    " .XXXXX..  ..XXXXXX.",
    " ..XXXXX.....XXXXX..",
    "  .XXXXXXXXXXXXXXX.",
    "  ..XXXXXXXXXXXXX..",
    "   ...XXXXXXXXX...",
    "     ...XXXXX...",
    "       .......",
] };
const UP_ARROW: Image = Image { hot: (6, 1), rows: &[
    "     ...",
    "    ..X..",
    "   ..XXX..",
    "  ..XXXXX..",
    " ..XXXXXXX..",
    "..XXXXXXXXX..",
    ".XXXXXXXXXXX.",
    "......X......",
    "     .X.",
    "     .X.",
    "     .X.",
    "     .X.",
    "     .X.",
    "     .X.",
    "     .X.",
    "     .X.",
    "     .X.",
    "     ...",
] };
const WAIT: Image = Image { hot: (5, 7), rows: &[
    "XXXXXXXXXXX",
    "X.........X",
    " X.......X ",
    " X.......X ",
    "  X.....X  ",
    "   X...X   ",
    "    X.X    ",
    "    X.X    ",
    "   X.X.X   ",
    "  X.....X  ",
    " X...X...X ",
    " X..XXX..X ",
    "X..XXXXX..X",
    "XXXXXXXXXXX",
] };

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::user::*;

    const ALL: [Shape; 15] = [
        Shape::Arrow, Shape::IBeam, Shape::Wait, Shape::Cross, Shape::UpArrow, Shape::SizeNwse, Shape::SizeNesw, Shape::SizeWe,
        Shape::SizeNs, Shape::SizeAll, Shape::No, Shape::Hand, Shape::AppStarting, Shape::Help, Shape::Hidden,
    ];

    #[test]
    fn system_cursors_have_one_handle_each_that_names_their_shape() {
        for (id, shape) in [(IDC_SIZEWE, Shape::SizeWe), (IDC_SIZENS, Shape::SizeNs), (IDC_SIZENWSE, Shape::SizeNwse), (IDC_SIZENESW, Shape::SizeNesw), (IDC_SIZEALL, Shape::SizeAll), (IDC_IBEAM, Shape::IBeam), (IDC_HAND, Shape::Hand)] {
            assert_eq!(Shape::from_id(id), Some(shape));
            assert_eq!(Shape::of_handle(shape.handle()), shape);
            assert_eq!(shape.handle(), Shape::from_id(id).unwrap().handle());
        }
        // The old IDC_SIZE is the four-way arrow.
        assert_eq!(Shape::from_id(IDC_SIZE), Some(Shape::SizeAll));
        assert_eq!(Shape::from_id(1), None);
        // NULL hides the pointer; a program's own cursor shows the arrow.
        assert_eq!(Shape::of_handle(0), Shape::Hidden);
        assert_eq!(Shape::of_handle(0x0050_0123), Shape::Arrow);
        // Distinct shapes, distinct handles.
        let handles: std::collections::HashSet<u32> = ALL.iter().filter(|s| **s != Shape::Hidden).map(|s| s.handle()).collect();
        assert_eq!(handles.len(), ALL.len() - 1);
    }

    #[test]
    fn border_hit_codes_give_the_resize_cursors() {
        assert_eq!(Shape::for_hit_test(HTLEFT), Some(Shape::SizeWe));
        assert_eq!(Shape::for_hit_test(HTRIGHT), Some(Shape::SizeWe));
        assert_eq!(Shape::for_hit_test(HTTOP), Some(Shape::SizeNs));
        assert_eq!(Shape::for_hit_test(HTBOTTOM), Some(Shape::SizeNs));
        assert_eq!(Shape::for_hit_test(HTTOPLEFT), Some(Shape::SizeNwse));
        assert_eq!(Shape::for_hit_test(HTBOTTOMRIGHT), Some(Shape::SizeNwse));
        assert_eq!(Shape::for_hit_test(HTTOPRIGHT), Some(Shape::SizeNesw));
        assert_eq!(Shape::for_hit_test(HTBOTTOMLEFT), Some(Shape::SizeNesw));
        assert_eq!(Shape::for_hit_test(HTCAPTION), Some(Shape::Arrow));
        assert_eq!(Shape::for_hit_test(HTERROR), Some(Shape::Arrow));
        assert_eq!(Shape::for_hit_test(HTCLIENT), None);
    }

    #[test]
    fn every_image_is_black_and_white_with_its_hot_spot_inside() {
        for shape in ALL {
            let Some(image) = shape.image() else {
                assert_eq!(shape, Shape::Hidden);
                continue;
            };
            let (w, h) = image.size();
            assert!(image.hot.0 >= 0 && image.hot.0 < w && image.hot.1 >= 0 && image.hot.1 < h, "{shape:?}");
            assert!(image.rows.iter().all(|r| r.bytes().all(|c| matches!(c, b'X' | b'.' | b' '))), "{shape:?}");
            // What it draws is inside its bounds, and the bounds are what
            // the screen restores.
            let (x0, y0, x1, y1) = shape.bounds((100, 100));
            let mut drawn = 0;
            shape.draw((100, 100), |x, y, colour| {
                assert!(x >= x0 && x < x1 && y >= y0 && y < y1, "{shape:?}");
                assert!(colour == 0 || colour == 0xFF_FFFF);
                drawn += 1;
            });
            assert!(drawn > 20, "{shape:?}");
        }
        // The resize cursors are centred on the hot spot; the arrow's is
        // its tip.
        assert_eq!(Shape::SizeWe.bounds((100, 100)), (90, 95, 111, 106));
        assert_eq!(Shape::Arrow.bounds((5, 5)).0, 5);
        let mut hidden = 0;
        Shape::Hidden.draw((0, 0), |_, _, _| hidden += 1);
        assert_eq!(hidden, 0);
    }

    #[test]
    fn a_frame_has_edges_and_corners_to_resize_by() {
        let rect = Rect::new(100, 100, 400, 300);
        let hit = |x, y| frame_hit(rect, x, y, BORDER, CORNER);
        assert_eq!(hit(100, 200), Some(HTLEFT));
        assert_eq!(hit(399, 200), Some(HTRIGHT));
        assert_eq!(hit(250, 100), Some(HTTOP));
        assert_eq!(hit(250, 299), Some(HTBOTTOM));
        assert_eq!(hit(101, 101), Some(HTTOPLEFT));
        assert_eq!(hit(398, 101), Some(HTTOPRIGHT));
        assert_eq!(hit(101, 298), Some(HTBOTTOMLEFT));
        assert_eq!(hit(398, 298), Some(HTBOTTOMRIGHT));
        // Along an edge near a corner: the corner's diagonal.
        assert_eq!(hit(100, 110), Some(HTTOPLEFT));
        assert_eq!(hit(390, 299), Some(HTBOTTOMRIGHT));
        // Inside, and outside.
        assert_eq!(hit(250, 200), None);
        assert_eq!(hit(99, 200), None);
    }

    #[test]
    fn resizing_moves_only_the_named_edges_and_keeps_a_minimum() {
        let start = Rect::new(100, 100, 400, 300);
        assert_eq!(resized(start, HTRIGHT, 50, 30, (100, 50)), Rect::new(100, 100, 450, 300));
        assert_eq!(resized(start, HTTOPLEFT, -20, -10, (100, 50)), Rect::new(80, 90, 400, 300));
        assert_eq!(resized(start, HTBOTTOMLEFT, 10, 10, (100, 50)), Rect::new(110, 100, 400, 310));
        // No smaller than the minimum; the opposite edge stays.
        assert_eq!(resized(start, HTLEFT, 1000, 0, (100, 50)), Rect::new(300, 100, 400, 300));
        assert_eq!(resized(start, HTBOTTOM, 0, -1000, (100, 50)), Rect::new(100, 100, 400, 150));
    }

    #[test]
    fn a_program_hides_the_pointer_with_show_cursor() {
        let shared = crate::win32::SharedState::default();
        assert_eq!(program_shape(&shared), Shape::Arrow);
        shared.gui.shown.set_cursor_handle(Shape::SizeNs.handle());
        assert_eq!(program_shape(&shared), Shape::SizeNs);
        shared.gui.shown.set_cursor_count(-1);
        assert_eq!(program_shape(&shared), Shape::Hidden);
    }

    #[test]
    fn a_pointer_image_is_blended_over_the_screen_by_its_alpha() {
        assert_eq!(blend(0x0012_3456, 0x00AB_CDEF), 0x00AB_CDEF, "see-through");
        assert_eq!(blend(0xFF12_3456, 0x00AB_CDEF), 0x0012_3456, "opaque");
        assert_eq!(blend(0x80FF_0000, 0x0000_00FF), 0x0080_007F, "half");
        // Premultiplied as Windows keeps it: straight once read.
        assert_eq!(unpremultiply(0x8040_2000), 0x807F_3F00);
        assert_eq!(unpremultiply(0x0012_3456), 0);
    }

    #[test]
    fn a_cursor_made_from_a_mask_and_colours_is_drawn_as_windows_draws_it() {
        const W: u32 = 0x00FF_FFFF;
        // 2 x 1, colour bitmap without alpha: the AND mask's set pixel is
        // see-through.
        let image = PointerImage::from_icon((2, 1, &[0, W]), Some((2, 1, &[0x0011_2233, 0x0044_5566], false)), (1, 0)).unwrap();
        assert_eq!(image.pixels, [0xFF11_2233, 0]);
        assert_eq!(image.bounds((10, 10)), (9, 10, 11, 11), "its hot spot at the pointer");
        // With alpha (32 bits): by it, the mask not looked at.
        let image = PointerImage::from_icon((2, 1, &[W, W]), Some((2, 1, &[0xFF11_2233, 0x8040_2000], true)), (0, 0)).unwrap();
        assert_eq!(image.pixels, [0xFF11_2233, 0x807F_3F00]);
        // Monochrome: AND over XOR, twice as tall.
        let image = PointerImage::from_icon((4, 2, &[0, 0, W, W, 0, W, 0, W]), None, (0, 0)).unwrap();
        assert_eq!(image.pixels, [0xFF00_0000, 0xFFFF_FFFF, 0, 0xFF00_0000], "black, white, see-through, inverted (black)");
        assert!(PointerImage::from_icon((0, 0, &[]), None, (0, 0)).is_none());
    }

    #[test]
    fn a_drag_image_keeps_its_alpha_or_leaves_out_its_colour_key() {
        let image = PointerImage::drag_image(2, 1, &[0xFF00_00FF, 0x0000_0000], true, 0, (1, 0)).unwrap();
        assert_eq!(image.pixels, [0xFF00_00FF, 0]);
        // No alpha anywhere: opaque, the key's pixels see-through.
        let image = PointerImage::drag_image(2, 1, &[0x00FF_00FF, 0x0012_3456], true, 0x00FF_00FF, (0, 0)).unwrap();
        assert_eq!(image.pixels, [0, 0xFF12_3456]);
        assert!(PointerImage::drag_image(2, 2, &[0; 3], false, 0, (0, 0)).is_none(), "too few pixels");
    }

    #[test]
    fn the_pointer_is_drawn_over_the_drag_image_it_carries() {
        // A 4 x 4 red drag image, half see-through, picked up at (2, 2).
        let drag = Arc::new(PointerImage { width: 4, height: 4, hot: (2, 2), pixels: vec![0x80FF_0000; 16] });
        let pointer = Pointer { shape: Shape::Arrow, image: None, drag: Some(drag.clone()) };
        let (x0, y0, x1, y1) = pointer.bounds((50, 50));
        let arrow = Shape::Arrow.bounds((50, 50));
        assert_eq!((x0, y0), (48, 48), "the drag image reaches up and left of the pointer");
        assert_eq!((x1, y1), (arrow.2.max(52), arrow.3.max(52)));
        let mut screen = std::collections::BTreeMap::new();
        pointer.draw((50, 50), |_, _| 0x0000_00FF, |x, y, c| {
            screen.insert((x, y), c);
        });
        assert_eq!(screen[&(48, 48)], 0x0080_007F, "the drag image over the screen");
        assert_eq!(screen[&(50, 50)], 0, "the arrow's black tip over it");
        // A program's own cursor in place of the shape, blended over the
        // drag image.
        let own = Arc::new(PointerImage { width: 1, height: 1, hot: (0, 0), pixels: vec![0x8000_FF00] });
        let pointer = Pointer { shape: Shape::Arrow, image: Some(own.clone()), drag: Some(drag) };
        let mut screen = std::collections::BTreeMap::new();
        pointer.draw((50, 50), |_, _| 0x0000_00FF, |x, y, c| {
            screen.insert((x, y), c);
        });
        assert_eq!(screen[&(50, 50)], blend(0x8000_FF00, 0x0080_007F));
        assert_eq!(screen[&(50, 51)], 0x0080_007F, "no arrow drawn: the drag image there");
        // Equal when they show the same images.
        let same = Pointer { shape: Shape::Arrow, image: Some(own), drag: None };
        assert_eq!(same.clone(), same);
        assert_ne!(same, Pointer::from(Shape::Arrow));
        // Hidden: nothing but the drag image.
        let hidden = Pointer { shape: Shape::Hidden, image: None, drag: None };
        assert_eq!(hidden.bounds((5, 5)), (5, 5, 5, 5));
    }
}
