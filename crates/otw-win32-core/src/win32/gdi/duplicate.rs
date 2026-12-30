//! The screen's frames for a program that takes its picture again and
//! again: DXGI's desktop duplication (#2754; the COM side is
//! `otw-win32-gfx3d`'s `d3d11::api::duplication`).
//!
//! A frame is new only when the picture changed. Whoever shows the screen
//! keeps a [`Feed`] beside its pixels: which parts each of the last frames
//! changed, what a capture must not show, where the pointer is and what it
//! looks like. On bare metal that is the desktop (`present.rs`, given with
//! [`set_host`]); in the headless runner, where nobody composes the
//! program's windows until they are asked for, each look does, at most
//! once a vertical blank and only when the program changed what it shows.
//!
//! A program that waits for the next frame sleeps with [`KEY_SCREEN`]:
//! whatever could make a look find something wakes it ([`stir`]), nothing
//! else does. With nobody duplicating the screen a frame costs the desktop
//! a counter.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use super::screen;
use crate::win32::cursor::{self, Pointer, PointerImage};
use crate::win32::gfx::{Rect, Region, Surface};
use crate::win32::{ApiContext, SharedState};

/// The key threads that wait for the screen's next frame sleep with, for
/// process 0 (whatever process they are of; kinds: `kobj::KEY_HANDLE`, ...).
pub const KEY_SCREEN: u64 = 13 << 56;

/// How many duplications there may be at once, of all processes (measured,
/// `dda2754`: the fifth is refused).
const MOST: u32 = 4;

/// How many duplications there are.
static TAKERS: AtomicU32 = AtomicU32::new(0);
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    // Each unit test's thread its own (they run side by side).
    static TEST_TAKERS: AtomicU32 = const { AtomicU32::new(0) };
    static TEST_MOMENT: AtomicU64 = const { AtomicU64::new(0) };
}
/// Counts what may give a duplication something new.
static MOMENT: AtomicU64 = AtomicU64::new(0);

fn moments<R>(f: impl FnOnce(&AtomicU64) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_MOMENT.with(f);
    }
    f(&MOMENT)
}

fn takers<R>(f: impl FnOnce(&AtomicU32) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_TAKERS.with(f);
    }
    f(&TAKERS)
}

/// Something on the screen changed: the threads waiting for a frame look.
pub fn stir() {
    moments(|m| m.fetch_add(1, Ordering::AcqRel));
    if watched() {
        crate::win32::kobj::wake(0, KEY_SCREEN);
    }
}

/// What a wait for the next frame counts from: read before the look that
/// finds nothing.
pub fn moment() -> u64 {
    moments(|m| m.load(Ordering::Acquire))
}

/// Whether anything duplicates the screen.
pub fn watched() -> bool {
    takers(|n| n.load(Ordering::Acquire)) != 0
}

/// The program changed what it shows, or moved its pointer. (With a host,
/// its desktop says when that is on the screen.)
pub(in crate::win32) fn drew() {
    if watched() && host().is_none() {
        stir();
    }
}

// ── What a frame changed ────────────────────────────────────────────────

/// The parts of the screen a frame changed, as few rectangles, gathered
/// from its rows.
#[derive(Clone, Debug, Default)]
pub struct Changed {
    boxes: Vec<Rect>,
}

impl Changed {
    /// Rows this far apart are still one rectangle's (a line of text and
    /// the next one).
    const GAP: i32 = 8;
    const BOXES: usize = 16;

    pub const fn new() -> Self {
        Self { boxes: Vec::new() }
    }

    /// Columns `x0..x1` of row `y` changed.
    pub fn row(&mut self, y: usize, x0: usize, x1: usize) {
        let row = Rect::new(x0 as i32, y as i32, x1 as i32, y as i32 + 1);
        let full = self.boxes.len() >= Self::BOXES;
        match self.boxes.last_mut() {
            Some(last) if full || (last.bottom..=last.bottom + Self::GAP).contains(&row.top) => *last = last.union(&row),
            _ => self.boxes.push(row),
        }
    }

    /// `rect` changed.
    pub fn rect(&mut self, rect: Rect) {
        if !rect.is_empty() {
            self.boxes.push(rect);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    /// Whether any of it may be inside `rect` (the rectangles kept have
    /// some more than what changed).
    pub fn touches(&self, rect: &Rect) -> bool {
        self.boxes.iter().any(|changed| !changed.intersect(rect).is_empty())
    }
}

/// What is known of the screen's frames beside its pixels.
#[derive(Debug)]
pub struct Feed {
    /// Counts the frames that changed the picture.
    frame: u64,
    /// When the last one was shown (microseconds of the uptime).
    shown_at: u64,
    /// The last frames that changed it, and where.
    history: VecDeque<(u64, Vec<Rect>)>,
    /// What captures show black: windows with a display affinity.
    masked: Region,
    /// The log-on or the elevation screen is shown: nobody may see it.
    secure: bool,
    /// Counts the screens there were: another mode is another one, and so
    /// is what comes after the secure screen. A duplication is of one.
    screen: u64,
    /// The pointer, where its hot spot is, and when either last changed.
    pointer: Option<(Pointer, (i32, i32))>,
    pointer_count: u64,
    pointer_at: u64,
    /// The last pointer that showed (not a hidden one), counted.
    shape: Option<Pointer>,
    shape_count: u64,
}

impl Default for Feed {
    fn default() -> Self {
        Self::new()
    }
}

impl Feed {
    /// The frames whose changes are remembered: a program that takes fewer
    /// is given the whole screen as changed.
    const HISTORY: usize = 32;

    pub const fn new() -> Self {
        Feed {
            frame: 0,
            shown_at: 0,
            history: VecDeque::new(),
            masked: Region { rects: Vec::new() },
            secure: false,
            screen: 0,
            pointer: None,
            pointer_count: 0,
            pointer_at: 0,
            shape: None,
            shape_count: 0,
        }
    }

    /// The screen shows a frame that differs from the last one in
    /// `changed`, and captures of it leave out `masked`; `secure`: nobody
    /// may capture it. (Nothing differs: no new frame.)
    pub fn frame(&mut self, mut changed: Changed, masked: Region, secure: bool, now_us: u64) {
        if masked != self.masked {
            for rect in self.masked.xor(&masked).rects {
                changed.rect(rect);
            }
            self.masked = masked;
        }
        let turned = secure != self.secure;
        self.secure = secure;
        self.screen += u64::from(turned);
        if !changed.is_empty() {
            self.frame += 1;
            self.shown_at = now_us;
            if watched() {
                if self.history.len() >= Self::HISTORY {
                    self.history.pop_front();
                }
                self.history.push_back((self.frame, changed.boxes));
            } else {
                self.history.clear();
            }
        } else if !turned {
            return;
        }
        stir();
    }

    /// The pointer looks like `pointer`, its hot spot at `at`.
    pub fn pointer(&mut self, pointer: &Pointer, at: (i32, i32), now_us: u64) {
        if self.pointer.as_ref().is_some_and(|(p, a)| *a == at && p == pointer) {
            return;
        }
        if pointer.shape != cursor::Shape::Hidden && self.shape.as_ref() != Some(pointer) {
            self.shape = Some(pointer.clone());
            self.shape_count += 1;
        }
        self.pointer = Some((pointer.clone(), at));
        self.pointer_count += 1;
        self.pointer_at = now_us;
        stir();
    }

    /// Another screen (its mode changed): nothing of the last one is known.
    pub fn restart(&mut self) {
        self.frame += 1;
        self.screen += 1;
        self.history.clear();
        self.masked = Region::empty();
        stir();
    }

    /// Where frames after `since` changed the screen, no part twice; None:
    /// that is not known.
    fn since(&self, since: u64) -> Option<Region> {
        if self.history.front().is_none_or(|&(first, _)| first > since + 1) {
            return None;
        }
        let mut region = Region::empty();
        for rect in self.history.iter().filter(|(frame, _)| *frame > since).flat_map(|(_, rects)| rects) {
            region = region.union_rect(rect);
        }
        Some(region)
    }
}

/// The screen as a host shows it.
pub struct Screen<'a> {
    pub feed: &'a Feed,
    pub width: usize,
    pub height: usize,
    /// The pixels are 0x00RRGGBB (`bgr`), else 0x00BBGGRR.
    pub bgr: bool,
    pub pixels: &'a [u32],
}

/// How the host gives its screen: it calls the closure once with it.
pub type Host = fn(&mut dyn FnMut(Screen<'_>));

static HOST: AtomicUsize = AtomicUsize::new(0);
#[cfg(any(test, feature = "testing"))]
std::thread_local! {
    // Each unit test's thread its own host (they run side by side).
    static TEST_HOST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The host's screen, from now on.
pub fn set_host(host: Host) {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_HOST.with(|h| h.set(host as usize));
    }
    HOST.store(host as usize, Ordering::Release);
}

fn host() -> Option<Host> {
    #[cfg(any(test, feature = "testing"))]
    let at = if crate::unit_tests() { TEST_HOST.with(|h| h.get()) } else { HOST.load(Ordering::Acquire) };
    #[cfg(not(any(test, feature = "testing")))]
    let at = HOST.load(Ordering::Acquire);
    // SAFETY: only `set_host` stores here, a `Host`.
    (at != 0).then(|| unsafe { core::mem::transmute::<usize, Host>(at) })
}

// ── The headless runner's screen ────────────────────────────────────────

/// The runner's screen as a program's last look composed it: its own
/// windows (`screen::compose_area`).
#[derive(Default)]
struct Own {
    feed: Feed,
    surface: Option<Surface>,
    /// The vertical blank it was composed at.
    blank: u64,
}

/// The vertical blank a time (ms) is before: 60 a second, as
/// `sync::blank` counts them.
fn blank_of(ms: u64) -> u64 {
    ms / 16
}

/// Compose the program's windows again if they changed since the last
/// look and a vertical blank came since.
fn compose_own(shared: &mut SharedState) {
    let now = shared.ticks();
    let mut own = core::mem::take(shared.ext.get_mut::<Own>());
    let us = crate::win32::clock::uptime_us();
    own.feed.pointer(&shared.gui.shown.share().pointer(), shared.gui.cursor, us);
    let (w, h) = (shared.gui.screen.0.max(1), shared.gui.screen.1.max(1));
    let same_size = own.surface.as_ref().is_some_and(|s| (s.width, s.height) == (w, h));
    if !same_size || (own.blank != blank_of(now) && shared.gui.take_dirty()) {
        own.blank = blank_of(now);
        let mut surface = Surface::new(w, h, 24);
        let whole = surface.bounds();
        screen::compose_area(shared, whole, &mut surface, true);
        let mut changed = Changed::new();
        match own.surface.as_ref().filter(|_| same_size) {
            Some(before) => {
                let width = w as usize;
                for (y, (was, is)) in before.pixels.chunks(width).zip(surface.pixels.chunks(width)).enumerate() {
                    let differs = |(a, b): (&u32, &u32)| (a ^ b) & 0xFF_FFFF != 0;
                    let Some(x0) = was.iter().zip(is).position(differs) else { continue };
                    let x1 = was.iter().zip(is).rposition(differs).map_or(width, |x| x + 1);
                    changed.row(y, x0, x1);
                }
            }
            None => {
                shared.gui.take_dirty();
                own.feed.restart();
                changed.rect(whole);
            }
        }
        // (Black in the surface already: the feed only says there is some.)
        let mut masked = Region::empty();
        for window in shared.gui.windows.iter().filter(|w| screen::on_the_desktop(w)) {
            if let Some(part) = screen::masked_part(window) {
                masked = masked.union_rect(&part.offset(window.x, window.y).intersect(&whole));
            }
        }
        own.surface = Some(surface);
        own.feed.frame(changed, masked, false, us);
    }
    *shared.ext.get_mut::<Own>() = own;
}

/// Milliseconds until the runner may compose what the program changed
/// since the last look; None: nothing waits for that.
pub fn due_in(ctx: &ApiContext) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let waits = host().is_none() && shared.gui.is_dirty() && shared.ext.find::<Own>().is_some_and(|own| own.blank == blank_of(shared.ticks()));
    waits.then(|| (16 - shared.ticks() % 16) as u32)
}

/// Call `f` with the screen as it is shown now.
fn with_screen<R>(ctx: &ApiContext, f: impl FnOnce(Screen<'_>) -> R) -> Option<R> {
    let mut f = Some(f);
    let mut result = None;
    if let Some(host) = host() {
        host(&mut |screen| {
            if let Some(f) = f.take() {
                result = Some(f(screen));
            }
        });
        return result;
    }
    let mut shared = ctx.shared.borrow_mut();
    compose_own(&mut shared);
    let own = shared.ext.get::<Own>();
    let surface = own.surface.as_ref()?;
    let f = f.take()?;
    Some(f(Screen { feed: &own.feed, width: surface.width as usize, height: surface.height as usize, bgr: true, pixels: &surface.pixels }))
}

// ── A duplication ───────────────────────────────────────────────────────

/// One of the [`MOST`] duplications, given back when it is dropped.
#[derive(Debug)]
struct Taker;

impl Taker {
    fn new() -> Option<Taker> {
        takers(|count| count.try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < MOST).then_some(n + 1))).ok().map(|_| Taker)
    }
}

impl Drop for Taker {
    fn drop(&mut self) {
        takers(|n| n.fetch_sub(1, Ordering::AcqRel));
    }
}

/// Why the screen cannot be duplicated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The secure screen is shown.
    Secure,
    /// As many as there may be are.
    TooMany,
}

/// A program's duplication of the screen: what it was given last.
#[derive(Debug)]
pub struct Duplicate {
    _taker: Taker,
    size: (u32, u32),
    /// The display's mode changes when it was made (`adapter`), and the
    /// screen it is of ([`Feed`]'s count).
    mode: u64,
    screen: u64,
    /// The last frame, pointer and pointer's shape it was given.
    frame: Option<u64>,
    pointer: u64,
    shape: u64,
}

/// A pointer's image as DXGI gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointerShape {
    /// DXGI_OUTDUPL_POINTER_SHAPE_TYPE: 2 a colour pointer (straight
    /// alpha), 4 a masked colour one (the top byte 0: the pixel; 0xFF: the
    /// screen XOR it).
    pub kind: u32,
    pub width: u32,
    pub height: u32,
    pub hot: (i32, i32),
    /// BGRA, `width * 4` bytes a row.
    pub pixels: Vec<u8>,
}

impl PointerShape {
    pub const COLOR: u32 = 2;
    pub const MASKED_COLOR: u32 = 4;

    /// `pointer`'s image (a drag's picture is not the pointer's); None:
    /// nothing shows.
    pub fn of(pointer: &Pointer) -> Option<PointerShape> {
        if pointer.shape == cursor::Shape::Hidden {
            return None;
        }
        if let Some(image) = &pointer.image {
            return Some(Self::of_image(image));
        }
        let (x0, y0, x1, y1) = pointer.shape.bounds((0, 0));
        let (width, height) = (x1 - x0, y1 - y0);
        let mut image = PointerImage { width, height, hot: (-x0, -y0), pixels: vec![0; (width.max(0) * height.max(0)) as usize] };
        pointer.shape.draw((0, 0), |x, y, colour| {
            if let Some(pixel) = image.pixels.get_mut(((y - y0) * width + (x - x0)) as usize) {
                *pixel = 0xFF00_0000 | colour;
            }
        });
        Some(Self::of_image(&image))
    }

    fn of_image(image: &PointerImage) -> PointerShape {
        let xors = |p: &u32| p >> 24 == 0 && *p != 0;
        let masked = image.pixels.iter().any(xors);
        let pixel = |&p: &u32| match (masked, p >> 24) {
            (false, _) => p,
            // (No part of a masked pointer is half see-through.)
            (true, 0) => 0xFF00_0000 | p,
            (true, alpha) if alpha < 128 => 0xFF00_0000,
            (true, _) => p & 0xFF_FFFF,
        };
        PointerShape {
            kind: if masked { Self::MASKED_COLOR } else { Self::COLOR },
            width: image.width.max(0) as u32,
            height: image.height.max(0) as u32,
            hot: image.hot,
            pixels: image.pixels.iter().map(pixel).flat_map(u32::to_le_bytes).collect(),
        }
    }
}

/// What a look at the screen gave a duplication.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// The frames since the last one given (0: only the pointer changed),
    /// when the last was shown (microseconds of the uptime; 0: none was),
    /// and where they changed the picture.
    pub frames: u32,
    pub shown_at: u64,
    pub dirty: Vec<Rect>,
    /// `dirty` takes in more than changed.
    pub coalesced: bool,
    /// Something on the screen is left out.
    pub masked: bool,
    /// When the pointer changed (0: it did not), where its picture's
    /// corner is (None: it is hidden), and its image if that is new.
    pub pointer_at: u64,
    pub pointer: Option<(i32, i32)>,
    pub shape: Option<PointerShape>,
}

/// What a look found.
#[derive(Clone, Debug)]
pub enum Look {
    Frame(Frame),
    Nothing,
    /// The duplication shows a screen that is no more.
    Lost,
}

impl Duplicate {
    /// A new duplication of the screen.
    pub fn new(ctx: &ApiContext) -> Result<Duplicate, Refused> {
        // (Counted first: the frames from here on are remembered.)
        let taker = Taker::new().ok_or(Refused::TooMany)?;
        let mode = crate::win32::adapter::generation();
        let (size, secure, screen) = with_screen(ctx, |s| ((s.width as u32, s.height as u32), s.feed.secure, s.feed.screen)).unwrap_or_default();
        if secure {
            return Err(Refused::Secure);
        }
        Ok(Duplicate { _taker: taker, size, mode, screen, frame: None, pointer: 0, shape: 0 })
    }

    /// The size of the screen it shows, in the screen's pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Whether the screen it shows is no more: another mode, or the secure
    /// screen in its place.
    pub fn lost(&self, ctx: &ApiContext) -> bool {
        self.mode != crate::win32::adapter::generation() || with_screen(ctx, |s| self.is_not_of(&s)).unwrap_or(true)
    }

    fn is_not_of(&self, screen: &Screen<'_>) -> bool {
        screen.feed.screen != self.screen || (screen.width as u32, screen.height as u32) != self.size
    }

    /// Look for something new since the last look that found something:
    /// `picture` (BGRA, the screen's size) becomes the screen's, only
    /// where it changed.
    pub fn look(&mut self, ctx: &ApiContext, picture: &mut [u8]) -> Look {
        if self.mode != crate::win32::adapter::generation() {
            return Look::Lost;
        }
        with_screen(ctx, |screen| self.look_at(&screen, picture)).unwrap_or(Look::Lost)
    }

    fn look_at(&mut self, screen: &Screen<'_>, picture: &mut [u8]) -> Look {
        let feed = screen.feed;
        if self.is_not_of(screen) {
            return Look::Lost;
        }
        let mut found = Frame { masked: !feed.masked.is_empty(), ..Frame::default() };
        if self.frame != Some(feed.frame) {
            let whole = Rect::new(0, 0, screen.width as i32, screen.height as i32);
            let known = self.frame.and_then(|since| feed.since(since));
            // (The first picture is all new, not more than what changed.)
            found.coalesced = known.is_none() && self.frame.is_some();
            let dirty = known.unwrap_or_else(|| Region::from_rect(whole)).intersect_rect(&whole);
            found.frames = self.frame.map_or(1, |since| u32::try_from(feed.frame - since).unwrap_or(u32::MAX));
            found.shown_at = feed.shown_at.max(1);
            for rect in &dirty.rects {
                copy(screen, rect, picture);
            }
            found.dirty = dirty.rects;
            self.frame = Some(feed.frame);
        }
        if let Some((pointer, at)) = &feed.pointer {
            let shown = pointer.shape != cursor::Shape::Hidden;
            if self.pointer != feed.pointer_count {
                self.pointer = feed.pointer_count;
                found.pointer_at = feed.pointer_at.max(1);
            }
            if shown {
                let (x, y, ..) = pointer.image.as_ref().map_or_else(|| pointer.shape.bounds(*at), |image| image.bounds(*at));
                found.pointer = Some((x, y));
            }
            if shown && self.shape != feed.shape_count {
                self.shape = feed.shape_count;
                found.shape = PointerShape::of(pointer);
            }
        }
        if found.frames == 0 && found.pointer_at == 0 {
            return Look::Nothing;
        }
        Look::Frame(found)
    }
}

/// `rect` of the screen into `picture` (BGRA), what captures leave out
/// black.
fn copy(screen: &Screen<'_>, rect: &Rect, picture: &mut [u8]) {
    let width = screen.width;
    let (x0, n) = (rect.left as usize, rect.width() as usize);
    for y in rect.top as usize..rect.bottom as usize {
        let at = y * width + x0;
        let (Some(from), Some(to)) = (screen.pixels.get(at..at + n), picture.get_mut(at * 4..(at + n) * 4)) else { return };
        for (to, &p) in to.chunks_exact_mut(4).zip(from) {
            let [a, b, c, _] = p.to_le_bytes();
            to.copy_from_slice(&if screen.bgr { [a, b, c, 0xFF] } else { [c, b, a, 0xFF] });
        }
    }
    for hidden in &screen.feed.masked.intersect_rect(rect).rects {
        for y in hidden.top as usize..hidden.bottom as usize {
            let row = (y * width + hidden.left as usize) * 4..(y * width + hidden.right as usize) * 4;
            for pixel in picture[row].chunks_exact_mut(4) {
                pixel.copy_from_slice(&[0, 0, 0, 0xFF]);
            }
        }
    }
}

/// What a capture of the desktop leaves out, told window by window from
/// the back: `place` is where the window shows on the screen, `part` what
/// of it captures show black (None: nothing), `opaque` whether it hides
/// what is behind it.
#[derive(Default)]
pub struct Masks {
    region: Region,
}

impl Masks {
    pub fn window(&mut self, place: &[Rect], part: Option<Rect>, opaque: bool) {
        if opaque && !self.region.is_empty() {
            for rect in place {
                self.region = self.region.subtract_rect(rect);
            }
        }
        let Some(part) = part else { return };
        for rect in place {
            self.region = self.region.union_rect(&rect.intersect(&part));
        }
    }

    pub fn region(self) -> Region {
        self.region
    }
}

#[cfg(test)]
#[path = "duplicate_tests.rs"]
mod tests;
