//! The pictures of the shell's windows while one of them goes with the
//! pointer (#2517). A window dragged looks the same in every frame, only
//! elsewhere, yet each frame laid out and drew all of its text, icons and
//! boxes again, and those of the shell's window under it. Now the first
//! frame after it moved draws each into a picture of its own size, and
//! that frame and the ones after copy the pictures to where the windows
//! are.
//!
//! The pictures are used only while nothing but the held window's place
//! changes: [`Shell::pointer_moved`] says so for each move, and whoever
//! drives the shell says when anything else of it changed
//! ([`Shell::window_changed`]): the next frame draws the windows again. A
//! window sized, or with another scale, look or active state, is drawn
//! again too.
//!
//! A picture has only the pixels the window draws: outside rounded
//! corners the frame keeps what is behind. The blinking caret of a text
//! box in the window is not in it, but drawn over each copy.
//!
//! It costs four bytes a pixel of the window (3.2 MB for Settings at
//! 125 %, 1050 x 770) from the first frame of a drag to its end; the
//! windows not in the part of the screen composed have none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::window_move::Held;
use super::*;
use crate::win32::gfx::Rgb;

/// A pixel of a picture the window did not draw: no colour has a top
/// byte.
const NOT_DRAWN: Rgb = 0xFF00_0000;

/// What a picture shows, but for the window's contents: another one is
/// another picture.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Looks {
    window: Held,
    size: (i32, i32),
    active: bool,
    scale: panel::Scale,
    /// The colours in use (dark, light, high contrast).
    palette: &'static theme::Palette,
}

struct Picture {
    looks: Looks,
    pixels: Surface,
    /// Where the window drew, in the picture's coordinates.
    shape: Region,
    /// The caret of its text box with the keyboard: where, and its colour.
    caret: Option<(Rect, Rgb)>,
}

#[derive(Default)]
pub(super) struct State {
    /// Only the held window's place changed since the last frame.
    only_moved: bool,
    pictures: Vec<Picture>,
}

impl Shell {
    /// Something of the shell's other than the place of the window held
    /// changed: the next frame draws the windows again.
    pub fn window_changed(&mut self) {
        *self.pictures.get_mut() = State::default();
    }

    /// The window held moved, its size kept, and nothing else changed.
    pub(super) fn window_only_moved(&mut self) {
        self.pictures.get_mut().only_moved = true;
    }

    fn looks(&self, window: Held, rect: Rect) -> Looks {
        let active = match window {
            Held::Window(ShellWindow::Explorer) => self.focus == Focus::Explorer,
            Held::Window(ShellWindow::GetStarted) => self.get_started_focused(),
            Held::Window(ShellWindow::Settings) | Held::Dialog => true,
            Held::Viewer => self.viewer_focused(),
            Held::Markup => self.markup_focused(),
            Held::TaskManager => self.taskmgr_focus,
        };
        Looks { window, size: (rect.width(), rect.height()), active, scale: panel::Scale::shell(), palette: theme::palette() }
    }

    /// Paint one of the shell's windows (`draw` draws it where it is):
    /// from its picture while a window is only moved, made now if there is
    /// none. Not at all where the painter's clip leaves nothing of it (a
    /// program's animation beside it, #2995).
    pub(super) fn paint_window(&self, p: &mut Painter<'_>, window: Held, draw: impl Fn(&mut Painter<'_>)) {
        let only_moved = self.pictures.borrow().only_moved;
        let Some(rect) = self.place_of(window).filter(|_| only_moved || self.menu.is_none()) else {
            return draw(p);
        };
        if !p.clip.intersects_rect(&rect) {
            return;
        }
        if !only_moved {
            return draw(p);
        }
        let looks = self.looks(window, rect);
        let kept = {
            let pictures = &mut self.pictures.borrow_mut().pictures;
            pictures.iter().position(|kept| kept.looks.window == window).map(|at| pictures.swap_remove(at))
        };
        let Some(picture) = kept.filter(|kept| kept.looks == looks).or_else(|| self.make_picture(looks, rect, &draw)) else {
            return draw(p);
        };
        copy_picture(p, &picture, rect);
        if let (Some((caret, colour)), Some((_, edit))) = (picture.caret, self.text_box()) {
            edit.paint_caret(p, caret.offset(rect.left, rect.top), colour);
        }
        self.pictures.borrow_mut().pictures.push(picture);
    }

    /// The window at `rect` drawn into a picture. None: no memory for one.
    fn make_picture(&self, looks: Looks, rect: Rect, draw: &impl Fn(&mut Painter<'_>)) -> Option<Picture> {
        let mut pixels = Surface::try_new(rect.width(), rect.height(), 24)?;
        pixels.pixels.fill(NOT_DRAWN);
        let clip = Region::from_rect(pixels.bounds());
        let mut p = Painter { surface: &mut pixels, clip, ox: -rect.left, oy: -rect.top, mirror: None, zoom: Default::default() };
        let caret = match self.text_box() {
            Some((_, edit)) => edit.without_caret(|| draw(&mut p)).1,
            None => {
                draw(&mut p);
                None
            }
        };
        let caret = caret.map(|caret| (caret.rect(), caret.colour)).filter(|(rect, _)| !rect.is_empty());
        let shape = drawn_shape(&pixels);
        Some(Picture { looks, pixels, shape, caret })
    }
}

/// Where `pixels` has pixels drawn.
fn drawn_shape(pixels: &Surface) -> Region {
    let width = pixels.width.max(1) as usize;
    let mut rects: Vec<Rect> = Vec::new();
    // The rectangles that reach down to the row before (the last ones).
    let mut open = 0;
    for (y, row) in pixels.pixels.chunks(width).enumerate() {
        let y = y as i32;
        let mut runs: Vec<(i32, i32)> = Vec::new();
        let mut x = 0;
        while let Some(start) = row[x..].iter().position(|&p| p != NOT_DRAWN).map(|n| x + n) {
            let end = row[start..].iter().position(|&p| p == NOT_DRAWN).map_or(width, |n| start + n);
            runs.push((start as i32, end as i32));
            x = end;
        }
        if rects[open..].iter().map(|r| (r.left, r.right)).eq(runs.iter().copied()) {
            for rect in &mut rects[open..] {
                rect.bottom = y + 1;
            }
        } else {
            open = rects.len();
            rects.extend(runs.iter().map(|&(left, right)| Rect::new(left, y, right, y + 1)));
        }
    }
    Region { rects }
}

/// Copy `picture` to `at`, inside the painter's clip.
fn copy_picture(p: &mut Painter<'_>, picture: &Picture, at: Rect) {
    let screen = p.surface.bounds();
    let (from_width, to_width) = (picture.pixels.width, p.surface.width);
    for rect in &picture.shape.rects {
        for to in p.clip.intersect_rect(&rect.offset(at.left, at.top)).intersect_rect(&screen).rects {
            let count = to.width() as usize;
            for y in to.top..to.bottom {
                let from = ((y - at.top) * from_width + to.left - at.left) as usize;
                let row = (y * to_width + to.left) as usize;
                p.surface.pixels[row..row + count].copy_from_slice(&picture.pixels.pixels[from..from + count]);
            }
        }
    }
}

#[cfg(test)]
impl Shell {
    /// Paint with every window drawn in full, the pictures left as they
    /// are.
    pub(super) fn without_pictures<R>(&self, paint: impl FnOnce() -> R) -> R {
        let kept = self.pictures.take();
        let result = paint();
        self.pictures.replace(kept);
        result
    }

    /// The sizes of the pictures kept.
    pub(super) fn picture_sizes(&self) -> Vec<(i32, i32)> {
        self.pictures.borrow().pictures.iter().map(|picture| picture.looks.size).collect()
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_shape_is_what_was_drawn_in_as_few_rectangles_as_its_rows_allow() {
        let mut pixels = Surface::new(8, 6, 24);
        assert_eq!(drawn_shape(&pixels).rects, [Rect::new(0, 0, 8, 6)], "black is drawn");
        pixels.pixels.fill(NOT_DRAWN);
        assert!(drawn_shape(&pixels).rects.is_empty());
        // Rounded at the top; a hole; an empty row; two runs in the last.
        for (y, runs) in [(0, vec![2..6]), (1, vec![0..8]), (2, vec![0..8]), (3, vec![0..3, 5..8]), (5, vec![0..1, 7..8])] {
            for x in runs.into_iter().flatten() {
                pixels.pixels[y * 8 + x] = 0x123456;
            }
        }
        let expected = [Rect::new(2, 0, 6, 1), Rect::new(0, 1, 8, 3), Rect::new(0, 3, 3, 4), Rect::new(5, 3, 8, 4), Rect::new(0, 5, 1, 6), Rect::new(7, 5, 8, 6)];
        assert_eq!(drawn_shape(&pixels).rects, expected);
    }
}
