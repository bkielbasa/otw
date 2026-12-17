//! What the desktop reads of a program without taking its lock (#270).
//!
//! The bare-metal desktop looked at every program under the program's
//! lock several times a frame: whether it drew anything new (once a
//! millisecond until it had), the pointer's shape it asks for (every
//! 30 ms), which window is under the pointer. With VLC playing a video
//! that was ~550 holds of vlc.exe's lock a second, each one making VLC's
//! threads wait behind the desktop. The few words of state these answers
//! need live here instead, in atomics the program's threads set (under
//! their lock, as they change the state) and the desktop reads without
//! it: the state itself, not a copy that could fall behind.

use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use crate::win32::cursor::Shape;
use crate::win32::gfx::{Rect, Region};
use crate::win32::user::WS_CHILD;
use crate::win32::GuiState;

/// The state shared with the desktop (`Published::share`).
#[derive(Debug)]
pub struct Shown {
    /// The program changed what it shows (drew in a window, changed one)
    /// since the desktop last looked.
    changed: AtomicBool,
    /// Counts the changes to the program's window surfaces (its windows'
    /// pixels, not a GL or hosted layer over them): the desktop keeps a
    /// copy of a surface while this stays the same (#277).
    drawn: AtomicU64,
    /// The cursor SetCursor last set (HCURSOR; 0 hides the pointer).
    cursor_handle: AtomicU32,
    /// ShowCursor's display count (below 0: hidden).
    cursor_count: AtomicI32,
    /// Counts the changes to the program's notification-area icons and
    /// its requests of the notification area (#556): the desktop gathers
    /// them again, under the program's lock, only when this moved.
    tray: AtomicU64,
    /// One of its threads is in a menu's modal loop (TrackPopupMenu, its
    /// menu bar): as with Windows' menu loop, which has the mouse
    /// captured, the desktop gives it every click, so one outside the
    /// menu closes it (#556: a notification-area icon's menu).
    menu: AtomicBool,
}

impl Shown {
    /// Whether the program changed what it shows since the last call
    /// (the desktop's question: it then draws a frame).
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }

    /// See `tray`.
    pub fn tray(&self) -> u64 {
        self.tray.load(Ordering::Acquire)
    }

    /// See `menu`.
    pub fn in_menu(&self) -> bool {
        self.menu.load(Ordering::Acquire)
    }

    /// The pointer's shape the program asks for.
    pub fn cursor(&self) -> Shape {
        if self.cursor_count.load(Ordering::Acquire) < 0 {
            return Shape::Hidden;
        }
        Shape::of_handle(self.cursor_handle.load(Ordering::Acquire))
    }
}

/// A program's side of [`Shown`] (in its `GuiState`). A copy of a
/// `GuiState` gets one of its own, not shared with the desktop.
#[derive(Debug)]
pub struct Published(Arc<Shown>);

impl Default for Published {
    fn default() -> Self {
        Self(Arc::new(Shown {
            // A new program has something to show.
            changed: AtomicBool::new(true),
            drawn: AtomicU64::new(0),
            cursor_handle: AtomicU32::new(Shape::Arrow.handle()),
            cursor_count: AtomicI32::new(0),
            tray: AtomicU64::new(0),
            menu: AtomicBool::new(false),
        }))
    }
}

impl Clone for Published {
    fn clone(&self) -> Self {
        Self(Arc::new(Shown {
            changed: AtomicBool::new(self.0.changed.load(Ordering::Acquire)),
            drawn: AtomicU64::new(self.0.drawn.load(Ordering::Acquire)),
            cursor_handle: AtomicU32::new(self.0.cursor_handle.load(Ordering::Acquire)),
            cursor_count: AtomicI32::new(self.0.cursor_count.load(Ordering::Acquire)),
            tray: AtomicU64::new(self.0.tray.load(Ordering::Acquire)),
            menu: AtomicBool::new(self.0.menu.load(Ordering::Acquire)),
        }))
    }
}

impl Published {
    /// The state for the desktop to read.
    pub fn share(&self) -> Arc<Shown> {
        self.0.clone()
    }

    /// Something the desktop shows changed, perhaps a window's pixels.
    pub fn mark_changed(&self) {
        self.0.drawn.fetch_add(1, Ordering::AcqRel);
        self.0.changed.store(true, Ordering::Release);
    }

    /// The program's notification-area icons (or its requests of it)
    /// changed.
    pub fn mark_tray_changed(&self) {
        self.0.tray.fetch_add(1, Ordering::AcqRel);
        self.0.changed.store(true, Ordering::Release);
    }

    /// A menu's modal loop starts (true) or ends.
    pub fn set_in_menu(&self, on: bool) {
        self.0.menu.store(on, Ordering::Release);
    }

    /// Only a layer over a window changed (a GL frame, another process's
    /// frame for a child window): the windows' surfaces did not (#277).
    pub fn mark_layer_changed(&self) {
        self.0.changed.store(true, Ordering::Release);
    }

    /// The count of changes to the program's window surfaces (see
    /// [`Shown`]'s `drawn`).
    pub fn drawn(&self) -> u64 {
        self.0.drawn.load(Ordering::Acquire)
    }

    pub fn changed(&self) -> bool {
        self.0.changed.load(Ordering::Acquire)
    }

    pub fn take_changed(&self) -> bool {
        self.0.take_changed()
    }

    /// The pointer's shape the program asks for.
    pub fn cursor(&self) -> Shape {
        self.0.cursor()
    }

    pub fn cursor_handle(&self) -> u32 {
        self.0.cursor_handle.load(Ordering::Acquire)
    }

    /// SetCursor: the handle it replaced.
    pub fn set_cursor_handle(&self, handle: u32) -> u32 {
        self.0.cursor_handle.swap(handle, Ordering::AcqRel)
    }

    pub fn cursor_count(&self) -> i32 {
        self.0.cursor_count.load(Ordering::Acquire)
    }

    /// ShowCursor: the display count after `delta`.
    pub fn add_cursor_count(&self, delta: i32) -> i32 {
        self.0.cursor_count.fetch_add(delta, Ordering::AcqRel) + delta
    }

    pub fn set_cursor_count(&self, count: i32) {
        self.0.cursor_count.store(count, Ordering::Release);
    }
}

/// A program as the desktop's last frame showed it, taken while the
/// desktop held its lock to draw it: which program the pointer is over
/// and the pointer it asks for are answered from these between frames,
/// without its lock. A window that moved, came or went marked the program
/// changed (`GuiState::mark_dirty`): the next frame (in at most 33 ms)
/// shows it and takes a new view, so the pointer goes by what the screen
/// shows.
pub struct View {
    pub shown: Arc<Shown>,
    /// Started by OTW itself in the background (the updater).
    pub background: bool,
    /// Its top-level windows the pointer can be over, back to front
    /// (as `user::top_level_at` finds them): each one's rectangle, and its
    /// window region (`SetWindowRgn`, relative to the window), outside
    /// which the pointer is not over it.
    pub windows: Vec<(Rect, Option<Region>)>,
    /// Where each of `windows` lets the pointer through (a layered
    /// window's transparent pixels, #337).
    pub through: Vec<crate::win32::see_through::Through>,
    /// It shows a top-level window the user can see ([`shows_a_window`]).
    pub has_window: bool,
}

impl View {
    pub fn of(gui: &GuiState, background: bool) -> Self {
        let shown: Vec<&crate::win32::GuestWindow> = gui.windows.iter().filter(|w| (w.parent == 0 || w.style & WS_CHILD == 0) && w.visible && !w.minimized).collect();
        let windows = shown.iter().map(|w| (Rect::sized(w.x, w.y, w.width, w.height), w.region.clone())).collect();
        let through = shown.iter().map(|w| crate::win32::see_through::mouse_through(w)).collect();
        Self { shown: gui.shown.share(), background, windows, through, has_window: shows_a_window(gui) }
    }

    fn at(&self, x: i32, y: i32) -> bool {
        self.windows.iter().zip(&self.through).any(|((r, region), through)| {
            r.contains(x, y) && region.as_ref().is_none_or(|region| region.contains(x - r.left, y - r.top)) && !through.at(x - r.left, y - r.top)
        })
    }
}

/// Whether a program shows a top-level window the user can see (WiX
/// Burn's elevated engine has only a WS_VISIBLE window of size 0 x 0, #135).
pub fn shows_a_window(gui: &GuiState) -> bool {
    gui.windows.iter().any(|w| w.style & WS_CHILD == 0 && !w.minimized && crate::win32::user::shown_to_the_user(w))
}

/// Whether one of the programs' windows (`views`, back to front) is at
/// (x, y).
pub fn over(views: &[View], x: i32, y: i32) -> bool {
    views.iter().any(|v| v.at(x, y))
}

/// The pointer's shape a program asks for: the front one with a window at
/// `at`, or (None) the front program with a window, not one OTW runs in
/// the background.
pub fn shape(views: &[View], at: Option<(i32, i32)>) -> Option<Shape> {
    let view = views.iter().rev().find(|v| match at {
        Some((x, y)) => v.at(x, y),
        None => !v.background && v.has_window,
    })?;
    Some(view.shown.cursor())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::GuestWindow;

    fn window(hwnd: u32, x: i32, y: i32, width: i32, height: i32) -> GuestWindow {
        GuestWindow { hwnd, x, y, width, height, visible: true, ..Default::default() }
    }

    fn program(windows: Vec<GuestWindow>, cursor: Shape) -> GuiState {
        let mut gui = GuiState::default();
        gui.windows = windows;
        gui.shown.set_cursor_handle(cursor.handle());
        gui
    }

    #[test]
    fn the_desktop_sees_a_programs_menu_loop_and_tray_changes_without_its_lock() {
        let gui = GuiState::default();
        let shown = gui.shown.share();
        assert!(!shown.in_menu());
        gui.shown.set_in_menu(true);
        assert!(shown.in_menu());
        gui.shown.set_in_menu(false);
        assert!(!shown.in_menu());
        let before = shown.tray();
        gui.mark_tray_changed();
        assert_eq!(shown.tray(), before + 1);
        assert!(shown.take_changed(), "and a frame is due");
    }

    #[test]
    fn the_view_finds_the_windows_top_level_at_finds() {
        let mut child = window(3, 0, 0, 500, 500);
        child.parent = 1;
        child.style = WS_CHILD;
        let mut minimized = window(4, 0, 0, 500, 500);
        minimized.minimized = true;
        let mut hidden = window(5, 0, 0, 500, 500);
        hidden.visible = false;
        let gui = program(vec![window(1, 10, 10, 100, 50), window(2, 200, 0, 50, 50), child, minimized, hidden], Shape::Arrow);
        let view = View::of(&gui, false);
        for (x, y) in [(10, 10), (109, 59), (110, 59), (9, 10), (220, 20), (300, 300), (0, 0)] {
            assert_eq!(view.at(x, y), crate::win32::user::top_level_at(&gui, x, y).is_some(), "at {x},{y}");
        }
    }

    #[test]
    fn a_shaped_window_is_under_the_pointer_only_inside_its_region() {
        // SetWindowRgn (#259): Windows hit-tests a shaped window by its
        // region, and so does top_level_at; the view must agree with it.
        let mut shaped = window(1, 100, 100, 200, 100);
        shaped.region = Some(Region { rects: vec![Rect::new(0, 0, 50, 50), Rect::new(150, 50, 200, 100)] });
        let behind = program(vec![window(2, 0, 0, 400, 400)], Shape::IBeam);
        let front = program(vec![shaped], Shape::Hand);
        let views = [View::of(&behind, false), View::of(&front, false)];
        for (x, y) in [(100, 100), (149, 149), (150, 100), (180, 120), (299, 199), (250, 150), (300, 150)] {
            assert_eq!(views[1].at(x, y), crate::win32::user::top_level_at(&front, x, y).is_some(), "at {x},{y}");
        }
        assert_eq!(shape(&views, Some((110, 110))), Some(Shape::Hand), "inside the region");
        assert_eq!(shape(&views, Some((180, 120))), Some(Shape::IBeam), "in its rectangle but cut out: the window behind");
        assert_eq!(shape(&views, Some((260, 160))), Some(Shape::Hand));
    }

    #[test]
    fn the_pointer_takes_the_front_program_s_shape_where_windows_overlap() {
        let back = program(vec![window(1, 0, 0, 100, 100)], Shape::IBeam);
        let front = program(vec![window(2, 50, 50, 100, 100)], Shape::Hand);
        let views = [View::of(&back, false), View::of(&front, false)];
        assert_eq!(shape(&views, Some((10, 10))), Some(Shape::IBeam));
        assert_eq!(shape(&views, Some((60, 60))), Some(Shape::Hand), "the front one's");
        assert_eq!(shape(&views, Some((300, 300))), None, "over the desktop");
        assert!(over(&views, 60, 60));
        assert!(!over(&views, 300, 300));
    }

    #[test]
    fn a_held_button_s_pointer_is_the_front_program_s_with_a_window() {
        let shown = program(vec![window(1, 0, 0, 100, 100)], Shape::SizeWe);
        let updater = program(vec![window(2, 0, 0, 100, 100)], Shape::Wait);
        let windowless = program(vec![window(3, 0, 0, 0, 0)], Shape::No);
        let views = [View::of(&shown, false), View::of(&updater, true), View::of(&windowless, false)];
        assert_eq!(shape(&views, None), Some(Shape::SizeWe), "not the background one, nor one without a window");
    }

    #[test]
    fn set_cursor_shows_without_a_new_view() {
        let gui = program(vec![window(1, 0, 0, 100, 100)], Shape::Arrow);
        let views = [View::of(&gui, false)];
        gui.shown.set_cursor_handle(Shape::Hand.handle());
        assert_eq!(shape(&views, Some((5, 5))), Some(Shape::Hand), "SetCursor between frames");
        gui.shown.add_cursor_count(-1);
        assert_eq!(shape(&views, Some((5, 5))), Some(Shape::Hidden));
    }

    #[test]
    fn a_new_program_has_something_to_show_once() {
        let published = Published::default();
        let shown = published.share();
        assert!(shown.take_changed(), "its first frame");
        assert!(!shown.take_changed(), "nothing new since");
        published.mark_changed();
        assert!(published.changed());
        assert!(shown.take_changed(), "the desktop sees the program's change without its lock");
        assert!(!published.changed(), "and the program sees that the desktop took it");
    }

    #[test]
    fn the_cursor_the_desktop_reads_is_the_one_the_program_set() {
        let published = Published::default();
        let shown = published.share();
        assert_eq!(shown.cursor(), Shape::Arrow);
        assert_eq!(published.set_cursor_handle(Shape::Hand.handle()), Shape::Arrow.handle());
        assert_eq!(shown.cursor(), Shape::Hand, "SetCursor shows at once");
        assert_eq!(published.add_cursor_count(-1), -1);
        assert_eq!(shown.cursor(), Shape::Hidden, "ShowCursor(FALSE) hides it");
        assert_eq!(published.add_cursor_count(1), 0);
        assert_eq!(shown.cursor(), Shape::Hand);
        published.set_cursor_handle(0);
        assert_eq!(shown.cursor(), Shape::of_handle(0));
    }

    #[test]
    fn a_copy_is_not_shared_with_the_desktop() {
        let published = Published::default();
        let shown = published.share();
        shown.take_changed();
        let copy = published.clone();
        copy.mark_changed();
        copy.set_cursor_handle(Shape::Hand.handle());
        assert!(!shown.take_changed());
        assert_eq!(shown.cursor(), Shape::Arrow);
    }
}
