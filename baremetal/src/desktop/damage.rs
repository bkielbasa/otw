//! Which part of the screen a frame must compose again (#1770). A window
//! dragged changes where it was and where it is, not the screen: when only
//! the programs changed anything since the last frame, the frame composes
//! and shows only the windows that changed (moved, drew, their layer's
//! picture or their caret did), where they were and where they are, less
//! what windows in front hide; of one whose program only drew pictures in
//! it, those rectangles (#2525); so too when a window of the shell's went
//! with the pointer (#2272). Inside that part each window is composed only
//! where no window in front covers it ([`Tracker::layout`]). What a window
//! is, see-through, with a layer over it or stretched, decides how its part
//! is composed, not whether the frame is a whole one (#2995); one that can
//! only be composed whole (washed out, [`Seen::in_parts`]) makes it so when
//! the part touches it.
//!
//! Anything else (the shell changed, a window came, went or changed its
//! place in the order, something drawn on the screen itself) is a whole
//! frame, as is one frame a second in any case: what this does not know of
//! shows then. Pure: the clock is passed in.

use alloc::vec::Vec;

use otw_vm::win32::caret::Shot as Caret;
use otw_vm::win32::gdi::dress::Dress;
use otw_vm::win32::gdi::{stretched, Changed, WindowShot};
use otw_vm::win32::gfx::{Rect, Region, Surface};

/// A top-level window as a frame composed it.
#[derive(Clone, Debug)]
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
    /// Nothing behind it shows where it does.
    pub solid: bool,
    /// It is washed out: its program does not respond.
    pub hung: bool,
    /// A part of it can be composed alone.
    pub in_parts: bool,
    /// What is copied is its stretched picture, the caret in it (#1771).
    pub stretched: bool,
    /// The caret, where it shows in it.
    pub caret: Option<Caret>,
    /// What else it shows: glass, a layer.
    pub dress: Dress,
}

impl Seen {
    /// Window `window` of a frame: `shot` at `at`, showing in `place`, its
    /// program's count at `drawn`, what of its surface `changed`, stretched
    /// by `stretch` (DPI). `washed`: it does not respond, and is washed out
    /// there (past its surface, for a moment, when their sizes differ).
    #[allow(clippy::too_many_arguments)]
    pub fn of(window: (u64, u32), at: (i32, i32), place: &[Rect], drawn: u64, changed: &Changed, shot: &WindowShot, stretch: Option<u32>, washed: Option<Rect>) -> Self {
        let mut place = Region { rects: place.to_vec() };
        if let Some(rect) = washed {
            place = place.union_rect(&rect);
        }
        Self {
            window,
            at,
            place: place.rects,
            drawn,
            copied: changed.any(),
            part: part_of(changed, at, stretch),
            solid: !shot.shows_behind() && washed.is_none(),
            hung: washed.is_some(),
            // (A stretched window's layer, and what is behind it, are in
            // its picture.)
            in_parts: washed.is_none() && (stretch.is_none() || shot.plain()),
            stretched: stretch.is_some(),
            caret: shot.caret().cloned(),
            dress: shot.dress(),
        }
    }

    /// What of this window changed since `before`, on the screen: where
    /// it showed then, and where it shows now.
    fn changed_since(&self, before: &Seen) -> (Region, Region) {
        let place = |of: &Seen| Region { rects: of.place.clone() };
        let caret = self.caret != before.caret;
        let moved = self.at != before.at || self.place != before.place || self.stretched != before.stretched || self.hung != before.hung;
        let dress = if moved { None } else { self.dress.changed_since(&before.dress) };
        let Some(mut dress) = dress.filter(|dress| !self.stretched || (dress.is_empty() && !caret)) else {
            return (place(before), place(self));
        };
        let mut drew = match &self.part {
            Some(part) => part.intersect(&place(self)),
            None if self.drawn == before.drawn && !self.copied => Region::empty(),
            None => place(self),
        };
        if !dress.is_empty() {
            dress.offset(self.at.0, self.at.1);
            drew = drew.union(&dress.intersect(&place(self)));
        }
        if !caret {
            return (Region::empty(), drew);
        }
        // The caret came, went or moved: its own pixels.
        let caret_of = |of: &Seen| of.caret.as_ref().map_or_else(Region::empty, |shot| shot.area(of.at.0, of.at.1));
        drew.rects.extend(caret_of(self).rects);
        (caret_of(before), drew)
    }
}

/// What a frame composed, back to front.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub screen: (i32, i32),
    pub windows: Vec<Seen>,
    /// Nothing but these windows, the background and the shell is in the
    /// frame (false: something is drawn on the screen itself, a screen of
    /// the shell's hides them).
    pub exact: bool,
}

/// A frame at least this old is followed by a whole one, whatever changed.
pub const WHOLE_EVERY_US: u64 = 1_000_000;

/// How many pixels `region` has (its rectangles apart from each other),
/// for the tests that count what a frame costs.
#[cfg(test)]
pub fn area(region: &Region) -> usize {
    region.rects.iter().map(|r| (r.width().max(0) as usize) * (r.height().max(0) as usize)).sum()
}

/// The part of the screen that differs between two frames' scenes, when
/// only their windows can differ, and the shell's in `moved`: where each
/// window that moved was and is, and what changed of the others, as far as
/// they show. None: all of it (see the module).
fn changed(before: &Scene, now: &Scene, moved: &[Rect]) -> Option<Region> {
    if !before.exact || !now.exact || before.screen != now.screen || before.windows.len() != now.windows.len() {
        return None;
    }
    let mut region = Region::empty();
    // Front to back: what the solid windows in front hide of one changes
    // nothing on the screen (one that moved is in the part where it was
    // and is). An animation in a window behind another is not composed at
    // all (#2525).
    let (mut over_before, mut over_now) = (Region::empty(), Region::empty());
    for (b, n) in before.windows.iter().zip(&now.windows).rev() {
        if b.window != n.window {
            return None;
        }
        let (was, is) = n.changed_since(b);
        for rect in was.subtract(&over_before).rects.iter().chain(&is.subtract(&over_now).rects) {
            region = region.union_rect(rect);
        }
        if b.solid {
            over_before.rects.extend_from_slice(&b.place);
        }
        if n.solid {
            over_now.rects.extend_from_slice(&n.place);
        }
    }
    let region = moved.iter().fold(region, |region, rect| region.union_rect(rect)).intersect_rect(&Rect::new(0, 0, now.screen.0, now.screen.1));
    let (parts, _) = layout(&now.windows, &region);
    let whole_only = parts.iter().zip(&now.windows).any(|(part, window)| !window.in_parts && !part.is_empty());
    (!whole_only).then_some(region)
}

/// Where inside `within` each of `windows` (back to front) is to be
/// composed: where it shows and no solid window in front of it does; and
/// where the background is, under them: where no solid window shows.
/// Composed in that order, the background first, each pixel is what a whole
/// frame has there.
fn layout(windows: &[Seen], within: &Region) -> (Vec<Region>, Region) {
    let mut open = within.clone();
    let mut parts: Vec<Region> = Vec::with_capacity(windows.len());
    for window in windows.iter().rev() {
        let place = Region { rects: window.place.clone() };
        parts.push(open.intersect(&place));
        if window.solid {
            open = open.subtract(&place);
        }
    }
    parts.reverse();
    (parts, open)
}

/// [`Seen::part`] of a window whose surface's corner is at `at` on the
/// screen, by what `changed` in the desktop's copy of it: of one stretched
/// by `stretch`, where its picture shows it.
pub fn part_of(changed: &Changed, at: (i32, i32), stretch: Option<u32>) -> Option<Region> {
    match (changed, stretch) {
        (Changed::Part(part), Some(dpi)) => Some(stretched::part_on_screen(part, at, dpi)),
        (Changed::Part(part), None) => {
            let mut part = part.clone();
            part.offset(at.0, at.1);
            Some(part)
        }
        _ => None,
    }
}

/// Frames composed whole since the last report, by why (OTW_PROFILE).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Whole {
    /// The shell changed (or it is the first one).
    pub shell: u32,
    /// The programs' windows did in a way that is not a part's.
    pub windows: u32,
    /// A second had passed since the last whole one.
    pub second: u32,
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
    upkeep: bool,
    whole: Whole,
}

impl Tracker {
    pub const fn new() -> Self {
        Self { scene: None, last_whole: 0, only_programs: false, moved: Vec::new(), upkeep: false, whole: Whole { shell: 0, windows: 0, second: 0 } }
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
        let before = self.scene.take().filter(|_| only_programs);
        let mut part = before.as_ref().and_then(|before| changed(before, &scene, &self.moved));
        self.moved.clear();
        self.upkeep = part.is_some() && now_us.saturating_sub(self.last_whole) >= WHOLE_EVERY_US;
        if self.upkeep {
            part = None;
        }
        if part.is_none() {
            self.last_whole = now_us;
            let why = match (self.upkeep, &before) {
                (true, _) => &mut self.whole.second,
                (_, Some(_)) => &mut self.whole.windows,
                _ => &mut self.whole.shell,
            };
            *why += 1;
        }
        self.scene = Some(scene);
        part
    }

    /// Whether the frame just planned is whole only because a second had
    /// passed: there is one a second at any rate, so what it takes says
    /// nothing of what the rate costs (`rate::Rate::frame`).
    pub fn upkeep(&self) -> bool {
        self.upkeep
    }

    /// Where inside `part` each window of the frame just planned is to be
    /// composed, back to front, and where the background is under them.
    pub fn layout(&self, part: &Region) -> (Vec<Region>, Region) {
        self.scene.as_ref().map_or_else(Default::default, |scene| layout(&scene.windows, part))
    }

    /// The whole frames since the last call, by why.
    pub fn take_whole(&mut self) -> Whole {
        core::mem::take(&mut self.whole)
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

/// Copy `background` into `frame` inside `open` ([`Tracker::layout`]). How
/// many pixels it copied.
pub fn copy_background(frame: &mut Surface, background: &Surface, open: &Region) -> usize {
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
