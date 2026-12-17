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
}
