//! Which part of the screen a frame must compose again (#1770). A window
//! dragged changes where it was and where it is, not the screen: when only
//! the programs changed anything since the last frame, and every window is
//! one whose surface, or its stretched picture (#2517), is simply copied,
//! the frame composes and shows only
//! the windows that changed (moved, drew, or their caret blinked), where
//! they were and where they are, less what windows in front hide; of one
//! whose program only drew pictures in it, those rectangles (#2525); so
//! too when a window of the shell's went with the pointer (#2272). Anything else (the shell changed, a window
//! came, went or changed its place in the order, a see-through window, a
//! video's layer, a program that keeps its lock) is a whole frame, as is
//! one frame a second in any case: what this does not know of shows then.
//! Pure: the clock is passed in.

use alloc::vec::Vec;

use otw_vm::win32::caret::Shot as Caret;
use otw_vm::win32::gdi::{Changed, WindowShot};
use otw_vm::win32::gfx::{Rect, Region, Surface};

/// A top-level window as a frame composed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// Its program (the desktop's id) and its handle.
    pub window: (u64, u32),
    /// Where its surface's corner is on the screen.
    pub at: (i32, i32),
    /// Where it shows on the screen.
    pub place: Vec<Rect>,
    /// Its program's count of changes to its windows' surfaces.
    pub drawn: u64,
    /// The desktop's copy of its surface was made again for this frame.
    pub copied: bool,
    /// The only part of it, on the screen, that its program drew in since
    /// the last frame, where that is known ([`part_of`], #2525): `drawn`
    /// and `copied` do not count then.
    pub part: Option<Region>,
    /// It is composed by copying its surface ([`copied_only`]).
    pub plain: bool,
    /// What is copied is its stretched picture, the caret in it (#1771).
    pub stretched: bool,
    /// The caret, where it shows in it.
    pub caret: Option<Caret>,
}

/// Whether a window is composed by copying its surface, or its stretched
/// picture: opaque, no layer over it, not washed out (`hung`). (A
/// stretched one made every frame a whole one before #2517: at 125 % any
/// program that knows nothing of DPI, wherever its window was.)
pub fn copied_only(shot: &WindowShot, hung: bool) -> bool {
    shot.plain() && !hung
}

/// What a frame composed, back to front.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub screen: (i32, i32),
    pub windows: Vec<Seen>,
    /// Nothing but these windows, the background and the shell is in the
    /// frame, and each window is as its program has it now (false: a
    /// program kept its lock, something is drawn on the screen itself, the
    /// shell's caret blinks in the frame).
    pub exact: bool,
}

/// A frame at least this old is followed by a whole one, whatever changed.
pub const WHOLE_EVERY_US: u64 = 1_000_000;
/// A part larger than this many hundredths of the screen is a whole frame.
pub const WHOLE_ABOVE: usize = 70;

/// How many pixels `region` has (its rectangles apart from each other).
pub fn area(region: &Region) -> usize {
    region.rects.iter().map(|r| (r.width().max(0) as usize) * (r.height().max(0) as usize)).sum()
}

/// The part of the screen that differs between two frames' scenes, when
/// only their windows can differ: where each window that moved was and is,
/// and what changed of the others, as far as they show. None: all of it
/// (see the module).
pub fn changed(before: &Scene, now: &Scene) -> Option<Region> {
    if !before.exact || !now.exact || before.screen != now.screen || before.windows.len() != now.windows.len() {
        return None;
    }
    let mut region = Region::empty();
    // Front to back: what the windows in front hide of one changes nothing
    // on the screen (each is opaque where it shows, `plain`; one that moved
    // is in the part where it was and is). An animation in a window behind
    // another is not composed at all (#2525).
    let (mut over_before, mut over_now) = (Region::empty(), Region::empty());
    for (b, n) in before.windows.iter().zip(&now.windows).rev() {
        if b.window != n.window || !b.plain || !n.plain {
            return None;
        }
        let (was, is) = n.changed_since(b);
        for rect in was.subtract(&over_before).rects.iter().chain(&is.subtract(&over_now).rects) {
            region = region.union_rect(rect);
        }
        over_before.rects.extend_from_slice(&b.place);
        over_now.rects.extend_from_slice(&n.place);
    }
    small(region, now.screen)
}

impl Seen {
    /// What of this window changed since `before`, on the screen: where
    /// it showed then, and where it shows now.
    fn changed_since(&self, before: &Seen) -> (Region, Region) {
        let place = |of: &Seen| Region { rects: of.place.clone() };
        let caret = self.caret != before.caret;
        if self.at != before.at || self.place != before.place || self.stretched != before.stretched || (caret && self.stretched) {
            return (place(before), place(self));
        }
        let mut drew = match &self.part {
            Some(part) => part.intersect(&place(self)),
            None if self.drawn == before.drawn && !self.copied => Region::empty(),
            None => place(self),
        };
        if !caret {
            return (Region::empty(), drew);
        }
        // The caret came, went or moved: its own pixels.
        let caret_of = |of: &Seen| of.caret.as_ref().map_or_else(Region::empty, |shot| shot.area(of.at.0, of.at.1));
        drew.rects.extend(caret_of(self).rects);
        (caret_of(before), drew)
    }
}

/// [`Seen::part`] of a window whose surface's corner is at `at` on the
/// screen, by what `changed` in the desktop's copy of it. (A stretched
/// window's picture is of other pixels: all of it, unless none changed.)
pub fn part_of(changed: &Changed, at: (i32, i32), stretched: bool) -> Option<Region> {
    match changed {
        Changed::Part(part) if part.is_empty() || !stretched => {
            let mut part = part.clone();
            part.offset(at.0, at.1);
            Some(part)
        }
        _ => None,
    }
}

/// `region` on a `screen` of this size; None when it is most of it.
fn small(region: Region, screen: (i32, i32)) -> Option<Region> {
    let screen = Rect::new(0, 0, screen.0, screen.1);
    let region = region.intersect_rect(&screen);
    let whole = (screen.width().max(0) as usize) * (screen.height().max(0) as usize);
    (area(&region) * 100 <= whole * WHOLE_ABOVE).then_some(region)
}

/// What the desktop remembers from frame to frame to compose only a part.
#[derive(Debug, Default)]
pub struct Tracker {
    scene: Option<Scene>,
    last_whole: u64,
    only_programs: bool,
    /// Where a window of the shell's was and is that moved since the last
    /// frame, nothing else of the shell's changed (#2272).
    moved: Vec<Rect>,
}

impl Tracker {
    pub const fn new() -> Self {
        Self { scene: None, last_whole: 0, only_programs: false, moved: Vec::new() }
    }

    /// A window of the shell's went from `was` to `is`: the next frame has
    /// both. Several moves before it are one: the places between, which no
    /// frame showed, are not kept.
    pub fn window_moved(&mut self, was: Rect, is: Rect) {
        if self.moved.is_empty() {
            self.moved.push(was);
        }
        self.moved.truncate(1);
        self.moved.push(is);
    }

    /// Whether such a move waits for a frame.
    pub fn window_waits(&self) -> bool {
        !self.moved.is_empty()
    }

    /// The part the next frame composes has `rect` too (the shell's caret,
    /// which blinks in the frame).
    pub fn also(&mut self, rect: Rect) {
        self.moved.push(rect);
    }

    /// The frame about to be drawn is drawn only because a program changed
    /// what it shows (`yes`) or a window of the shell's moved
    /// ([`window_moved`](Self::window_moved)), not for anything else of the
    /// shell's. Asked for again before each frame: a frame not told of is
    /// a whole one.
    pub fn only_programs(&mut self, yes: bool) {
        self.only_programs = yes;
    }

    /// The frame has something this knows nothing of (the screenshot
    /// overlay): the next one is whole.
    pub fn forget(&mut self) {
        self.scene = None;
        self.moved.clear();
    }

    /// The frame at `now_us` composes `scene`: the part of the screen to
    /// compose and show, or None for all of it.
    pub fn plan(&mut self, now_us: u64, scene: Scene) -> Option<Region> {
        let only_programs = core::mem::take(&mut self.only_programs);
        let before = self.scene.take();
        let part = match &before {
            Some(before) if only_programs && now_us.saturating_sub(self.last_whole) < WHOLE_EVERY_US => {
                changed(before, &scene).and_then(|part| small(self.moved.iter().fold(part, |part, rect| part.union_rect(rect)), scene.screen))
            }
            _ => None,
        };
        self.moved.clear();
        if part.is_none() {
            self.last_whole = now_us;
        }
        self.scene = Some(scene);
        part
    }
}

/// Copy `background` into `frame` outside the rectangles (x0, y0, x1, y1)
/// windows will cover.
pub fn copy_uncovered(frame: &mut Surface, background: &Surface, covered: &[(i32, i32, i32, i32)]) {
    let width = frame.width;
    let mut spans: Vec<(i32, i32)> = Vec::new();
    for y in 0..frame.height {
        spans.clear();
        spans.extend(covered.iter().filter(|c| y >= c.1 && y < c.3).map(|c| (c.0.max(0), c.2.min(width))));
        spans.sort_unstable();
        let row = (y * width) as usize;
        let mut x = 0;
        for &(start, end) in spans.iter().chain(core::iter::once(&(width, width))) {
            if start > x {
                frame.pixels[row + x as usize..row + start as usize].copy_from_slice(&background.pixels[row + x as usize..row + start as usize]);
            }
            x = x.max(end);
        }
    }
}

/// [`copy_uncovered`] inside `within` only (`covered`: where the windows
/// show). How many pixels it copied.
pub fn copy_uncovered_within(frame: &mut Surface, background: &Surface, covered: &[Rect], within: &Region) -> usize {
    let open = within.subtract(&Region { rects: covered.to_vec() });
    let screen = frame.bounds().intersect(&background.bounds());
    let mut copied = 0;
    for rect in &open.rects {
        let rect = rect.intersect(&screen);
        if rect.is_empty() {
            continue;
        }
        let (left, right) = (rect.left as usize, rect.right as usize);
        for y in rect.top..rect.bottom {
            let (row, from) = ((y * frame.width) as usize, (y * background.width) as usize);
            frame.pixels[row + left..row + right].copy_from_slice(&background.pixels[from + left..from + right]);
        }
        copied += (right - left) * (rect.bottom - rect.top) as usize;
    }
    copied
}
