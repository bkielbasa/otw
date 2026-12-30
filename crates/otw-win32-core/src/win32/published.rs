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

use crate::win32::cursor::{Pointer, PointerImage, Shape};
use std::sync::Mutex;
use crate::win32::gfx::{Rect, Region};
use crate::win32::user::WS_CHILD;
use crate::win32::GuiState;

/// What a program's first change since the desktop last looked calls
/// (0: nothing), from the program's thread, perhaps with its lock held:
/// it must only wake the desktop.
static ON_CHANGE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The desktop's wake (#2272), set once by the kernel.
pub fn set_on_change(hook: fn()) {
    ON_CHANGE.store(hook as usize, Ordering::Release);
}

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
    /// One of its threads is in DoDragDrop's loop: as Windows' drag loop
    /// has the mouse captured, the desktop gives it all the input until
    /// the drop, wherever the pointer is (over another program, the
    /// shell), and shows the pointer it sets (the drag cursors).
    drag: AtomicBool,
    /// One of its threads is in the move/size loop of a window held by the
    /// button (#2272): Windows' loop has the mouse captured, so while the
    /// button is down every move is its, wherever the pointer is (it runs
    /// ahead of the window dragged, onto another program's), and the
    /// release. The desktop asks nothing else of a report then.
    moving: AtomicBool,
    /// Where that loop last put the window it moves: the window, and its
    /// place on the screen ([`pack_moved`]; 0: none). The desktop draws
    /// the window there while the program's lock is busy (#3037).
    moved: AtomicU64,
    /// Its keyboard layout (an HKL; 0: the system's, `kbdlayout::current`):
    /// what keys type for it, and what `GetKeyboardLayout` answers (#505).
    /// The desktop sets it as it asks the program to switch (so keys typed
    /// at once type in the new one); the program as it switches itself
    /// (`ActivateKeyboardLayout`), and when it has answered the request,
    /// its old one back if its window refused (#692).
    layout: AtomicU32,
    /// The image of the program's own cursor (CreateIconIndirect) SetCursor
    /// last set, with its handle (#666).
    cursor_image: Mutex<Option<(u32, Arc<PointerImage>)>>,
    /// The image its drag carries under the pointer (IDragSourceHelper),
    /// and whether it is shown (IDropTargetHelper::Show).
    drag_image: Mutex<Option<Arc<PointerImage>>>,
    drag_image_hidden: AtomicBool,
}

impl Shown {
    /// Its keyboard layout (0: the system's).
    pub fn layout(&self) -> u32 {
        self.layout.load(Ordering::Acquire)
    }

    pub fn set_layout(&self, hkl: u32) {
        self.layout.store(hkl, Ordering::Release);
    }

    /// Whether the program changed what it shows since the last call
    /// (the desktop's question: it then draws a frame).
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }

    /// The program changed what it shows. The first change since the
    /// desktop last asked (`take_changed`) tells the desktop (#2272:
    /// `set_on_change`), so that it looks now rather than at its next
    /// timer tick; the changes after it, until it asks again, tell no one.
    /// Whether this one told.
    pub(crate) fn note_changed(&self) -> bool {
        let first = !self.changed.swap(true, Ordering::AcqRel);
        if first {
            let hook = ON_CHANGE.load(Ordering::Acquire);
            if hook != 0 {
                // SAFETY: only `set_on_change` stores here, a `fn()`.
                (unsafe { core::mem::transmute::<usize, fn()>(hook) })();
            }
            // (The headless runner's screen duplicated, #2754.)
            crate::win32::gdi::duplicate::drew();
        }
        first
    }

    /// See `tray`.
    pub fn tray(&self) -> u64 {
        self.tray.load(Ordering::Acquire)
    }

    /// See `menu`.
    pub fn in_menu(&self) -> bool {
        self.menu.load(Ordering::Acquire)
    }

    /// See `drag`.
    pub fn in_drag(&self) -> bool {
        self.drag.load(Ordering::Acquire)
    }

    /// See `moving`.
    pub fn moves_window(&self) -> bool {
        self.moving.load(Ordering::Acquire)
    }

    /// The window its move loop moves and where the loop last put it on
    /// the screen, in the program's own units (see `moved`).
    pub fn moved(&self) -> Option<(u32, i32, i32)> {
        unpack_moved(self.moved.load(Ordering::Acquire))
    }

    /// The pointer's shape the program asks for.
    pub fn cursor(&self) -> Shape {
        if self.cursor_count.load(Ordering::Acquire) < 0 {
            return Shape::Hidden;
        }
        Shape::of_handle(self.cursor_handle.load(Ordering::Acquire))
    }

    /// What the pointer shows for the program: its shape, the image of
    /// its own cursor, and (in its drag) the drag image.
    pub fn pointer(&self) -> Pointer {
        let shape = self.cursor();
        let handle = self.cursor_handle.load(Ordering::Acquire);
        let image = self.cursor_image.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().filter(|(h, _)| *h == handle).map(|(_, image)| image.clone());
        let drag = match self.in_drag() && !self.drag_image_hidden.load(Ordering::Acquire) {
            true => self.drag_image.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone(),
            false => None,
        };
        Pointer { shape, image, drag }
    }
}

/// A program's side of [`Shown`] (in its `GuiState`). A copy of a
/// `GuiState` gets one of its own, not shared with the desktop.
#[derive(Debug)]
pub struct Published(Arc<Shown>);

/// See [`Published::moving_window`].
pub struct MovingWindow(Arc<Shown>);

impl Drop for MovingWindow {
    fn drop(&mut self) {
        self.0.moving.store(false, Ordering::Release);
        self.0.moved.store(0, Ordering::Release);
    }
}

/// A window and its place in one word (0: none): the handle, then x and
/// y as 16 bits each. A place that does not fit is not told (None).
fn pack_moved(hwnd: u32, x: i32, y: i32) -> Option<u64> {
    let (x, y) = (i16::try_from(x).ok()?, i16::try_from(y).ok()?);
    (hwnd != 0).then(|| u64::from(hwnd) << 32 | u64::from(x as u16) << 16 | u64::from(y as u16))
}

fn unpack_moved(word: u64) -> Option<(u32, i32, i32)> {
    (word != 0).then(|| ((word >> 32) as u32, i32::from((word >> 16) as u16 as i16), i32::from(word as u16 as i16)))
}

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
            drag: AtomicBool::new(false),
            moving: AtomicBool::new(false),
            moved: AtomicU64::new(0),
            layout: AtomicU32::new(0),
            cursor_image: Mutex::new(None),
            drag_image: Mutex::new(None),
            drag_image_hidden: AtomicBool::new(false),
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
            drag: AtomicBool::new(self.0.drag.load(Ordering::Acquire)),
            // (Its loop's end is told to the state it began in.)
            moving: AtomicBool::new(false),
            moved: AtomicU64::new(0),
            layout: AtomicU32::new(self.0.layout.load(Ordering::Acquire)),
            cursor_image: Mutex::new(self.0.cursor_image.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()),
            drag_image: Mutex::new(self.0.drag_image.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()),
            drag_image_hidden: AtomicBool::new(self.0.drag_image_hidden.load(Ordering::Acquire)),
        }))
    }
}

impl Published {
    /// The program's keyboard layout (an HKL): its own, else the system's.
    pub fn layout(&self) -> u32 {
        match self.0.layout() {
            0 => crate::win32::kbdlayout::current(),
            hkl => hkl,
        }
    }

    pub fn set_layout(&self, hkl: u32) {
        self.0.set_layout(hkl);
    }

    /// The state for the desktop to read.
    pub fn share(&self) -> Arc<Shown> {
        self.0.clone()
    }

    /// Something the desktop shows changed, perhaps a window's pixels.
    pub fn mark_changed(&self) {
        self.mark_drawn();
    }

    /// [`mark_changed`](Self::mark_changed): the count of changes with
    /// this one.
    pub fn mark_drawn(&self) -> u64 {
        let count = self.0.drawn.fetch_add(1, Ordering::AcqRel) + 1;
        self.0.note_changed();
        count
    }

    /// The program's notification-area icons (or its requests of it)
    /// changed.
    pub fn mark_tray_changed(&self) {
        self.0.tray.fetch_add(1, Ordering::AcqRel);
        self.0.note_changed();
    }

    /// A menu's modal loop starts (true) or ends.
    pub fn set_in_menu(&self, on: bool) {
        self.0.menu.store(on, Ordering::Release);
    }

    /// See [`Shown`]'s `drag`.
    pub fn in_drag(&self) -> bool {
        self.0.in_drag()
    }

    /// DoDragDrop's loop starts (true) or ends.
    pub fn set_in_drag(&self, on: bool) {
        self.0.drag.store(on, Ordering::Release);
    }

    /// The move/size loop of a window held by the button starts; it ends
    /// when what this gives is dropped.
    pub fn moving_window(&self) -> MovingWindow {
        self.0.moving.store(true, Ordering::Release);
        MovingWindow(self.0.clone())
    }

    /// That loop put top-level window `hwnd` at (x, y): the desktop draws
    /// it there at once, also while this program's lock is busy (#3037).
    /// Nothing outside a move loop (the place is then the frame's to read
    /// under the lock, as ever).
    pub fn window_moved(&self, hwnd: u32, x: i32, y: i32) {
        if self.0.moving.load(Ordering::Acquire) {
            self.0.moved.store(pack_moved(hwnd, x, y).unwrap_or(0), Ordering::Release);
        }
    }

    /// Only a layer over a window changed (a GL frame, another process's
    /// frame for a child window), or where a window is: the windows'
    /// surfaces did not (#277).
    pub fn mark_layer_changed(&self) {
        self.0.note_changed();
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

    /// The image of the program's own cursor `handle` (None: a system
    /// cursor, or one without an image).
    pub fn set_cursor_image(&self, handle: u32, image: Option<Arc<PointerImage>>) {
        *self.0.cursor_image.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = image.map(|image| (handle, image));
    }

    /// The image the program's drag carries (None: none, or the drag is
    /// over), shown.
    pub fn set_drag_image(&self, image: Option<Arc<PointerImage>>) {
        *self.0.drag_image.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = image;
        self.0.drag_image_hidden.store(false, Ordering::Release);
        self.mark_layer_changed();
    }

    /// The drag image changed while the drag goes on (a drop description
    /// came or went, #710): shown or hidden as it was.
    pub fn replace_drag_image(&self, image: Option<Arc<PointerImage>>) {
        *self.0.drag_image.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = image;
        self.mark_layer_changed();
    }

    /// IDropTargetHelper::Show: the drag image shown (true) or hidden
    /// while a target draws.
    pub fn show_drag_image(&self, shown: bool) {
        self.0.drag_image_hidden.store(!shown, Ordering::Release);
        self.mark_layer_changed();
    }

    /// See [`Shown::pointer`].
    pub fn pointer(&self) -> Pointer {
        self.0.pointer()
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
#[derive(Clone)]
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
    /// Its process (set by the desktop, which knows it), and the handles
    /// of `windows`: what a drag over it is told of ([`window_at`]).
    pub pid: u32,
    pub hwnds: Vec<u32>,
    /// The scale its windows are stretched by (#1771): `windows` are in
    /// its logical units, a point of the screen is mapped to them.
    pub stretch: Option<u32>,
    /// The band of the desktop's Z order each of `windows` is drawn in
    /// (`zorder::band`, #1857): a topmost window is over every program's
    /// others, one put at the bottom under them.
    pub bands: Vec<u8>,
}

impl View {
    pub fn of(gui: &GuiState, background: bool) -> Self {
        let shown: Vec<&crate::win32::GuestWindow> = gui.windows.iter().filter(|w| (w.parent == 0 || w.style & WS_CHILD == 0) && w.visible && !w.minimized).collect();
        let windows = shown.iter().map(|w| (Rect::sized(w.x, w.y, w.width, w.height), w.region.clone())).collect();
        let through = shown.iter().map(|w| crate::win32::see_through::mouse_through(w)).collect();
        let hwnds = shown.iter().map(|w| w.hwnd).collect();
        let bands = shown.iter().map(|w| crate::win32::zorder::band(w)).collect();
        let stretch = crate::win32::virtualized::stretch(gui);
        Self { shown: gui.shown.share(), background, windows, through, has_window: shows_a_window(gui), pid: 0, hwnds, stretch, bands }
    }

    /// Its window `hwnd` is at (x, y) now, though this view was taken
    /// before (its move loop put it there while the desktop could not have
    /// its lock, [`Shown::moved`]): how far it went from where the view
    /// has it, the view following. None: not a window of the view, or
    /// there already.
    pub fn follow_moved(&mut self, hwnd: u32, x: i32, y: i32) -> Option<(i32, i32)> {
        let index = self.hwnds.iter().position(|h| *h == hwnd)?;
        let rect = &mut self.windows.get_mut(index)?.0;
        let by = (x - rect.left, y - rect.top);
        if by == (0, 0) {
            return None;
        }
        *rect = Rect::offset(rect, by.0, by.1);
        Some(by)
    }

    /// The band of its window on top at (x, y), if one is there.
    pub fn band_at(&self, x: i32, y: i32) -> Option<u8> {
        self.window_at(x, y).map(|index| self.band(index))
    }

    fn band(&self, index: usize) -> u8 {
        self.bands.get(index).copied().unwrap_or(crate::win32::zorder::NORMAL)
    }

    /// Whether one of its windows is at (x, y), as [`over`] finds it.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.at(x, y)
    }

    fn at(&self, x: i32, y: i32) -> bool {
        self.window_at(x, y).is_some()
    }

    /// Which of its top-level windows is at (x, y) of the screen, the
    /// front one first.
    fn window_at(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = match self.stretch {
            Some(dpi) => crate::win32::virtualized::point_to_logical((x, y), dpi),
            None => (x, y),
        };
        self.windows.iter().zip(&self.through).enumerate().rev().find_map(|(index, ((r, region), through))| {
            (r.contains(x, y) && region.as_ref().is_none_or(|region| region.contains(x - r.left, y - r.top)) && !through.at(x - r.left, y - r.top)).then_some(index)
        })
    }
}

/// Which view (of `views`, back to front) has the window on top at (x, y)
/// and which of its windows, as the desktop draws them (#1857): a window
/// of a higher band (`zorder::band`) over any other, else the front
/// program's.
fn top_at(views: &[View], x: i32, y: i32) -> Option<(usize, usize)> {
    let hits: Vec<(usize, usize)> = views.iter().enumerate().filter_map(|(at, v)| v.window_at(x, y).map(|index| (at, index))).collect();
    let bands: Vec<u8> = hits.iter().map(|&(at, index)| views[at].band(index)).collect();
    crate::win32::zorder::on_top(&bands).map(|at| hits[at])
}

/// The program window at (x, y) on the screen, as the views show it (the
/// one drawn on top there): its process and top-level window.
pub fn window_at(views: &[View], x: i32, y: i32) -> Option<(u32, u32)> {
    top_at(views, x, y).map(|(at, index)| (views[at].pid, views[at].hwnds.get(index).copied().unwrap_or(0)))
}

/// The program that is in DoDragDrop's loop, if any (it has the pointer).
pub fn dragging(views: &[View]) -> Option<&View> {
    views.iter().find(|v| v.shown.in_drag())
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

/// The program whose pointer is shown: the one whose window is drawn on
/// top at `at` ([`top_at`], #1857), or (None) the front program with a
/// window, not one OTW runs in the background.
fn pointing(views: &[View], at: Option<(i32, i32)>) -> Option<&View> {
    match at {
        Some((x, y)) => top_at(views, x, y).map(|(at, _)| &views[at]),
        None => views.iter().rev().find(|v| !v.background && v.has_window),
    }
}

/// The pointer's shape a program asks for ([`pointing`]).
pub fn shape(views: &[View], at: Option<(i32, i32)>) -> Option<Shape> {
    Some(pointing(views, at)?.shown.cursor())
}

/// [`shape`], with the program's own cursor image: what the desktop draws.
pub fn pointer(views: &[View], at: Option<(i32, i32)>) -> Option<Pointer> {
    Some(pointing(views, at)?.shown.pointer())
}

/// How long the desktop waits for a program's lock at most while the
/// program gives it up as programs do (a call holds it for microseconds,
/// a slow one for milliseconds): past that the program is busy, and the
/// desktop draws it as it last took it (#563). A millisecond: the wait is
/// urgent (the desktop has the lock at its next release), so the calls
/// that hold it for microseconds are all waited out, and a frame or a
/// move of the mouse never stands still for one program's slow call
/// (#3037: it was 50 ms, three frames of a display that the pointer and
/// every window dragged stood still, each time a program was first found
/// in a long call).
pub const LOOK_WAIT_US: u64 = 1_000;

/// How long a look for one act of the user's waits (a click on a taskbar
/// button, the window a closed dialog gives the keyboard back to, the
/// session's end): once an act, not once a frame, and the act is done to
/// the window meant only with the lock.
pub const ACT_WAIT_US: u64 = 50_000;

/// What the desktop takes a program's lock for ([`Answering::wait_us`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// To draw its windows into a frame.
    Frame,
    /// What every step may do: input for it, what the pointer is over,
    /// its tray icons, the screen's size.
    Step,
    /// One act of the user's ([`ACT_WAIT_US`]).
    Act,
}

/// Whether a program lets the desktop have its lock, as the desktop's
/// looks find (#563). The desktop never waits for a program's lock
/// without limit: a program that keeps it (OTW's own programs run
/// inside one call; a call that loops) froze the whole screen, keys and
/// pointer, as on Windows no hung program can: the window manager draws
/// a hung program's windows as they last were (ghosted after five
/// seconds) and goes on.
///
/// Only one hold counts (#2026): two looks that found the lock busy
/// prove it kept for the time between them only when no other hold began
/// in between (`BigLock::holds_begun`). A busy process's threads take
/// and give up the lock thousands of times a second; a look that did not
/// wait found it taken by chance, and two such looks five seconds apart
/// (the desktop draws once a second when nothing changes, and a stalled
/// desktop not at all) said "not responding" of a program whose threads
/// went on looking for messages. And even one hold that lasts does not
/// decide alone: a thread waiting for a message answers, and one that
/// looked since the hold began answers ([`crate::win32::procs::Heartbeat::hung`]).
#[derive(Debug, Default)]
pub struct Answering {
    /// When the looks began to find its lock busy in the same hold (0: the
    /// last look had it).
    since: AtomicU64,
    /// Which hold ([`BigLock::holds_begun`] when it was first found busy).
    ///
    /// [`BigLock::holds_begun`]: crate::kernel::lock::BigLock::holds_begun
    hold: AtomicU64,
    /// It was said not to respond ([`Turn::Unanswered`]).
    said: AtomicBool,
}

/// What a look's outcome changed ([`Answering::looked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Same,
    /// Its lock was busy, though the look before had it.
    Busy,
    /// One hold has kept its lock for [`crate::win32::procs::HUNG_AFTER_US`]:
    /// its threads that do not wait for a message do not respond (their
    /// windows ghosted, "(Not responding)"; [`Answering::note`]).
    Unanswered,
    /// The look had its lock again, or found it in another hold, after it
    /// was said not to respond.
    Answered,
}

impl Answering {
    /// How long a look may wait for the lock, in microseconds (`hold`:
    /// the lock's `BigLock::holds_begun` now). A program that answers is
    /// waited for a moment ([`LOOK_WAIT_US`], an act [`ACT_WAIT_US`]).
    /// One found busy is not waited for again in the hold it was found in
    /// (the desktop draws and points at what it last took of it, and
    /// looks once its lock is free, [`Missed`]); a frame waits that
    /// moment again once the lock was given up and taken anew, since a
    /// lock that changes hands is had at its next release (#3037).
    pub fn wait_us(&self, why: Why, hold: u64) -> u64 {
        match (self.busy_since(), why) {
            (None, Why::Act) => ACT_WAIT_US,
            (None, Why::Frame | Why::Step) => LOOK_WAIT_US,
            (Some(_), Why::Frame) if self.hold.load(Ordering::Acquire) != hold => LOOK_WAIT_US,
            (Some(_), _) => 0,
        }
    }

    /// A look at `now_us` had the lock (`got`) or found it busy, in the
    /// lock's hold number `hold` (`BigLock::holds_begun` as the look
    /// ended). A look that finds another hold than the one before found
    /// the lock given up in between: it answered (if it was said not to),
    /// and the time begins anew.
    pub fn looked(&self, got: bool, hold: u64, now_us: u64) -> Turn {
        if got {
            self.since.store(0, Ordering::Release);
            return if self.said.swap(false, Ordering::AcqRel) { Turn::Answered } else { Turn::Same };
        }
        let since = self.since.load(Ordering::Acquire);
        if since == 0 || self.hold.load(Ordering::Acquire) != hold {
            // (Never 0: that says it answers.)
            self.hold.store(hold, Ordering::Release);
            self.since.store(now_us.max(1), Ordering::Release);
            return if self.said.swap(false, Ordering::AcqRel) { Turn::Answered } else { Turn::Busy };
        }
        if now_us.saturating_sub(since) >= crate::win32::procs::HUNG_AFTER_US && !self.said.swap(true, Ordering::AcqRel) {
            return Turn::Unanswered;
        }
        Turn::Same
    }

    /// [`Answering::looked`], and what it says told to the process's
    /// heartbeat (the desktop's every look; `beat` finds it, None for a
    /// process that has not told of itself): one hold kept the lock for
    /// [`crate::win32::procs::HUNG_AFTER_US`] since when the looks first
    /// found it, or it was given up.
    pub fn note(&self, got: bool, hold: u64, now_us: u64, beat: impl FnOnce() -> Option<Arc<crate::win32::procs::Heartbeat>>) -> Turn {
        let turn = self.looked(got, hold, now_us);
        let kept = match turn {
            Turn::Unanswered => self.busy_since(),
            Turn::Answered => None,
            Turn::Same | Turn::Busy => return turn,
        };
        if let Some(beat) = beat() {
            beat.set_kept(kept);
        }
        turn
    }

    /// When the looks began to find its lock busy (None: the last one had
    /// it).
    pub fn busy_since(&self) -> Option<u64> {
        let since = self.since.load(Ordering::Acquire);
        (since != 0).then_some(since)
    }

    /// Whether it does not respond (its lock busy for
    /// [`crate::win32::procs::HUNG_AFTER_US`]).
    pub fn unanswered(&self) -> bool {
        self.said.load(Ordering::Acquire)
    }
}

/// Each top-level window of a program and its thread, as a look under its
/// lock found them: what decides whether each answers while the lock is
/// busy ([`kept_window_hung`], #2026).
pub fn window_threads(gui: &GuiState) -> Vec<(u32, u32)> {
    gui.windows.iter().filter(|w| w.style & WS_CHILD == 0).map(|w| (w.hwnd, w.thread)).collect()
}

/// Whether window `hwnd` of a program whose lock is busy does not answer
/// at `now`: its thread's own looks for messages decide, as its heartbeat
/// has them ([`crate::win32::procs::Heartbeat::hung`]), the thread as
/// `threads` ([`window_threads`]) last had it (one not there: windows any
/// thread takes the messages of). Not that the desktop could not have the
/// lock (#2026).
pub fn kept_window_hung(beat: Option<&crate::win32::procs::Heartbeat>, threads: &[(u32, u32)], hwnd: u32, now: u64) -> bool {
    let thread = threads.iter().find(|&&(window, _)| window == hwnd).map_or(0, |&(_, thread)| thread);
    beat.is_some_and(|beat| beat.hung(thread, now))
}

/// How many inputs wait for a program that keeps its lock, at most (the
/// oldest moves go first).
pub const OWED_INPUT: usize = 512;

/// What the desktop owes a program it could not have the lock of (#563):
/// the input meant for it, in order, and the changes it must hear of. It
/// gets them at the desktop's first look that has its lock.
#[derive(Debug, Default)]
pub struct Owed {
    input: std::sync::Mutex<std::collections::VecDeque<crate::win32::RawInput>>,
    /// The screen changed size (`user::screen_changed`).
    pub screen: AtomicBool,
    /// Its active window is to be made inactive (another program, or the
    /// shell, took the foreground).
    pub deactivate: AtomicBool,
    /// This window is to be activated again (0: none): a dialog of the
    /// shell's over it closed (#3036).
    activate: AtomicU32,
    /// The pointer left its windows for the shell or another program
    /// (`user::pointer_left_program`, #699).
    pub left: AtomicBool,
    /// The user switched to a window of it at the shell (`owed_switch`).
    switch: std::sync::Mutex<Option<u32>>,
}

#[path = "owed_switch.rs"]
mod owed_switch;

impl Owed {
    /// Its active window is to be made inactive: an activation it did not
    /// hear of yet is off.
    pub fn owe_deactivation(&self) {
        self.activate.store(0, Ordering::Release);
        self.deactivate.store(true, Ordering::Release);
    }

    /// `hwnd` is to be activated again, after any deactivation it is owed
    /// (#3036: a program busy while a question of the shell's was up and
    /// answered never heard it was in use again, and had no focus).
    pub fn owe_activation(&self, hwnd: u32) {
        self.activate.store(hwnd, Ordering::Release);
    }

    /// Stop owing an activation (the program is deactivated at once).
    pub fn forget_activation(&self) {
        self.activate.store(0, Ordering::Release);
    }

    /// Tell `gui` of the activation changes owed: the deactivation, then
    /// the activation (its threads take them in that order). Whether there
    /// was anything to hear.
    pub fn settle_activation(&self, gui: &mut GuiState) -> bool {
        let deactivated = self.deactivate.swap(false, Ordering::AcqRel) && gui.active_hwnd != 0;
        if deactivated {
            gui.pending_deactivate = true;
        }
        let hwnd = self.activate.swap(0, Ordering::AcqRel);
        let activated = hwnd != 0 && crate::win32::user::activate_again(gui, hwnd);
        deactivated || activated
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, std::collections::VecDeque<crate::win32::RawInput>> {
        self.input.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Input for it while its lock is busy. A move after a move replaces
    /// it (as the program's own queue does); when full, the oldest move
    /// goes, else the input (keys and buttons are kept in order).
    pub fn push_input(&self, event: crate::win32::RawInput) {
        use crate::win32::RawInput::Move;
        let mut queue = self.queue();
        // Back over its windows: the moves tell it where the pointer is.
        if let Move { .. } = event {
            self.left.store(false, Ordering::Release);
        }
        if let (Move { .. }, Some(Move { .. })) = (event, queue.back()) {
            queue.pop_back();
        }
        if queue.len() >= OWED_INPUT {
            match queue.iter().position(|e| matches!(e, Move { .. })) {
                Some(at) => {
                    queue.remove(at);
                }
                None => return,
            }
        }
        queue.push_back(event);
    }

    /// The pointer left its windows while its lock was busy: the moves
    /// owed to it are dropped (they would tell it the pointer is still
    /// there), and it hears of the leave after the rest of its input.
    pub fn pointer_left(&self) {
        use crate::win32::RawInput::Move;
        self.queue().retain(|e| !matches!(e, Move { .. }));
        self.left.store(true, Ordering::Release);
    }

    /// Whether input waits for it (new input must wait behind it).
    pub fn has_input(&self) -> bool {
        !self.queue().is_empty()
    }

    /// Whether anything waits for it.
    pub fn any(&self) -> bool {
        self.has_input()
            || self.screen.load(Ordering::Acquire)
            || self.deactivate.load(Ordering::Acquire)
            || self.activate.load(Ordering::Acquire) != 0
            || self.left.load(Ordering::Acquire)
            || self.switch_waits()
    }

    /// The input owed, oldest first (it is the program's now).
    pub fn take_input(&self) -> Vec<crate::win32::RawInput> {
        self.queue().drain(..).collect()
    }
}

#[path = "published_missed.rs"]
mod missed;
pub use missed::{Missed, Slow, SlowLook};

#[cfg(test)]
#[path = "answering_tests.rs"]
mod answering_tests;

#[cfg(test)]
#[path = "frame_look_tests.rs"]
mod frame_look_tests;

#[cfg(test)]
#[path = "published_change_tests.rs"]
mod change_tests;

#[cfg(test)]
#[path = "published_owed_tests.rs"]
mod owed_tests;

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

    /// #1857: the pointer's shape and the drop target are those of the
    /// window drawn on top: a back program's topmost window over the
    /// front program's, the front program's over one put at the bottom
    /// (`zorder::band`).
    #[test]
    fn the_pointer_and_the_drop_target_follow_the_desktops_bands() {
        use crate::win32::user::WS_EX_TOPMOST;
        let view = |windows: Vec<GuestWindow>, cursor, pid| {
            let mut v = View::of(&program(windows, cursor), false);
            v.pid = pid;
            v
        };
        let topmost = GuestWindow { ex_style: WS_EX_TOPMOST, ..window(1, 0, 0, 100, 100) };
        let mut lowered = window(3, 60, 60, 100, 100);
        crate::win32::zorder::set_lowered(&mut lowered, true);
        let views = [view(vec![topmost, window(4, 140, 140, 50, 50)], Shape::IBeam, 10), view(vec![lowered, window(2, 50, 50, 100, 100)], Shape::Hand, 20)];
        assert_eq!(shape(&views, Some((60, 60))), Some(Shape::IBeam), "the back program's topmost window");
        assert_eq!(window_at(&views, 60, 60), Some((10, 1)));
        assert_eq!(window_at(&views, 120, 120), Some((20, 2)), "the front program's");
        assert_eq!(shape(&views, Some((155, 155))), Some(Shape::IBeam), "its other window over the front one's put at the bottom");
        assert_eq!(window_at(&views, 155, 155), Some((10, 4)));
        assert_eq!(views[1].band_at(155, 100), Some(crate::win32::zorder::BOTTOM));
        assert_eq!(window_at(&views, 155, 100), Some((20, 3)), "where nothing is over it");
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
    fn the_desktop_draws_a_programs_own_cursor_and_its_drag_image() {
        use crate::win32::cursor::PointerImage;
        let gui = program(vec![window(1, 0, 0, 100, 100)], Shape::Arrow);
        let views = [View::of(&gui, false)];
        let own = Arc::new(PointerImage { width: 1, height: 1, hot: (0, 0), pixels: vec![0xFF00_0000] });
        gui.shown.set_cursor_handle(0x0050_0001);
        gui.shown.set_cursor_image(0x0050_0001, Some(own.clone()));
        let at = pointer(&views, Some((5, 5))).unwrap();
        assert!(at.image.as_ref().is_some_and(|i| Arc::ptr_eq(i, &own)), "SetCursor of a cursor it made");
        // Another cursor set since: not that image.
        gui.shown.set_cursor_handle(Shape::Hand.handle());
        assert_eq!(pointer(&views, Some((5, 5))).unwrap(), Shape::Hand.into());
        // The drag image shows only while it drags, and not while a
        // target hides it (IDropTargetHelper::Show(FALSE)).
        let drag = Arc::new(PointerImage { width: 2, height: 2, hot: (1, 1), pixels: vec![0xFF00_0000; 4] });
        gui.shown.set_drag_image(Some(drag.clone()));
        assert!(views[0].shown.pointer().drag.is_none(), "not dragging");
        gui.shown.set_in_drag(true);
        assert!(views[0].shown.pointer().drag.is_some_and(|d| Arc::ptr_eq(&d, &drag)));
        gui.shown.show_drag_image(false);
        assert!(views[0].shown.pointer().drag.is_none());
        gui.shown.show_drag_image(true);
        assert!(views[0].shown.pointer().drag.is_some());
        gui.shown.set_drag_image(None);
        assert!(views[0].shown.pointer().drag.is_none());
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

    /// #563: the desktop's looks at a program that keeps its lock. The
    /// first look waits [`LOOK_WAIT_US`]; while it is busy in that hold no
    /// look waits (#3037: `frame_look_tests`); after five seconds it does
    /// not respond, once; a look that has the lock again says it answers.
    #[test]
    fn a_program_that_keeps_its_lock_is_busy_then_not_responding() {
        let hung = crate::win32::procs::HUNG_AFTER_US;
        let a = Answering::default();
        assert_eq!(a.wait_us(Why::Frame, 6), LOOK_WAIT_US);
        assert_eq!(a.wait_us(Why::Step, 6), LOOK_WAIT_US);
        // (One hold, the lock's 7th, all along.)
        assert_eq!(a.looked(true, 6, 10), Turn::Same);
        assert_eq!(a.looked(false, 7, 1_000), Turn::Busy);
        assert_eq!(a.busy_since(), Some(1_000));
        assert_eq!(a.wait_us(Why::Frame, 7), 0, "a frame does not wait for the hold it was found in");
        assert_eq!(a.wait_us(Why::Step, 7), 0, "input does not wait");
        assert_eq!(a.looked(false, 7, 1_000 + hung - 1), Turn::Same);
        assert!(!a.unanswered());
        assert_eq!(a.looked(false, 7, 1_000 + hung), Turn::Unanswered);
        assert!(a.unanswered());
        assert_eq!(a.looked(false, 7, 1_000 + 2 * hung), Turn::Same, "said once");
        assert_eq!(a.looked(true, 8, 1_000 + 3 * hung), Turn::Answered);
        assert!(!a.unanswered());
        assert_eq!(a.busy_since(), None);
        assert_eq!(a.wait_us(Why::Frame, 8), LOOK_WAIT_US);
        // Busy for a moment (a slow call), then had again: never said.
        assert_eq!(a.looked(false, 9, 0), Turn::Busy, "busy at time 0 still counts");
        assert_eq!(a.busy_since(), Some(1));
        assert_eq!(a.looked(true, 9, 30_000), Turn::Same);
    }

    #[test]
    fn input_owed_to_a_busy_program_waits_in_order() {
        use crate::win32::RawInput;
        let owed = Owed::default();
        assert!(!owed.any());
        owed.push_input(RawInput::Move { x: 1, y: 1 });
        owed.push_input(RawInput::Move { x: 2, y: 2 });
        owed.push_input(RawInput::Key { vk: 0x41, down: true, ch: Some(0x61), origin: None, given: None });
        owed.push_input(RawInput::Move { x: 3, y: 3 });
        assert!(owed.has_input() && owed.any());
        assert_eq!(
            owed.take_input(),
            vec![RawInput::Move { x: 2, y: 2 }, RawInput::Key { vk: 0x41, down: true, ch: Some(0x61), origin: None, given: None }, RawInput::Move { x: 3, y: 3 }],
            "a move replaces the move before it"
        );
        assert!(!owed.any());
        // Full: moves go first, keys stay.
        owed.push_input(RawInput::Move { x: 0, y: 0 });
        for i in 0..OWED_INPUT as u32 {
            owed.push_input(RawInput::Key { vk: i, down: true, ch: None, origin: None, given: None });
        }
        let input = owed.take_input();
        assert_eq!(input.len(), OWED_INPUT);
        assert!(input.iter().all(|e| matches!(e, RawInput::Key { .. })), "the move made room");
        for i in 0..=OWED_INPUT as u32 {
            owed.push_input(RawInput::Key { vk: i, down: true, ch: None, origin: None, given: None });
        }
        assert_eq!(owed.take_input().len(), OWED_INPUT, "bounded");
        owed.screen.store(true, Ordering::Release);
        assert!(owed.any());
    }

    #[test]
    fn a_busy_program_the_pointer_left_hears_of_it_without_its_stale_moves() {
        // #699: the pointer left a program whose lock was busy: the moves
        // owed to it go (they would tell it the pointer is still there),
        // its keys stay, and it hears of the leave; the pointer back over
        // it before then: no leave.
        use crate::win32::RawInput;
        let owed = Owed::default();
        owed.push_input(RawInput::Move { x: 1, y: 1 });
        owed.push_input(RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None });
        owed.pointer_left();
        assert!(owed.any() && owed.left.load(Ordering::Acquire));
        assert_eq!(owed.take_input(), vec![RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None }]);
        assert!(owed.any(), "the leave is owed");
        owed.push_input(RawInput::Move { x: 2, y: 2 });
        assert!(!owed.left.load(Ordering::Acquire), "back over it");
    }
}
