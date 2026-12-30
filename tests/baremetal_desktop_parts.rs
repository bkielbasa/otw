//! What a small animation in a window costs the desktop (#2525), counted
//! in pixels at each stage of a frame, on the host: the kernel's own
//! `damage.rs` and `present.rs` with the window composer, on a 1920x1080
//! screen where one window (a browser's) covers all but the taskbar's
//! place and draws a picture 64 pixels square a frame. Each frame is also
//! compared with one composed whole from nothing.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/desktop/damage.rs"]
mod damage;
#[allow(dead_code)]
#[path = "../baremetal/src/desktop/frames.rs"]
mod frames;
#[allow(dead_code)]
#[path = "../baremetal/src/desktop/present.rs"]
mod present;

use otw_vm::win32::cursor::Shape;
use otw_vm::win32::gdi::duplicate::{Duplicate, Look};
use otw_vm::win32::gdi::{shoot_window_at, SurfaceCopies, WindowShot};
use otw_vm::win32::gfx::{Rect, Region, Surface};
use otw_vm::win32::user::shown_rects;
use otw_vm::win32::{ApiContext, GuestWindow, SharedState};

const SCREEN: (i32, i32) = (1920, 1080);
const TOP: u32 = 0x10;
const NO_POINTER: (i32, i32) = (-500, -500);
/// A popup's style: no frame, so no border of it is cut off.
const POPUP: u32 = 0x8000_0000;
const BROWSER: usize = 0;
const NOTEPAD: usize = 1;

/// The screen copy is one for the whole kernel: one test at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Pixels one frame took at each stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cost {
    /// From the programs' surfaces to the desktop's copies of them, with
    /// the programs' locks.
    copied: usize,
    /// From those copies and the background into the frame.
    composed: usize,
    /// Of the frame, looked at for what differs from the screen.
    compared: usize,
    /// To the framebuffer.
    sent: usize,
}

struct Desk {
    /// Back to front.
    programs: Vec<SharedState>,
    background: Surface,
    frame: Surface,
    copies: SurfaceCopies,
    tracker: damage::Tracker,
    screen: present::ScreenCopy,
    framebuffer: Vec<u32>,
    now_us: u64,
}

fn program(n: u32, rect: Rect) -> SharedState {
    let mut shared = SharedState::default();
    shared.gui.windows.push(GuestWindow { hwnd: TOP, x: rect.left, y: rect.top, width: rect.width(), height: rect.height(), visible: true, style: POPUP, ..GuestWindow::default() });
    let mut surface = Surface::new(rect.width(), rect.height(), 24);
    for (i, p) in surface.pixels.iter_mut().enumerate() {
        *p = (i as u32).wrapping_mul(0x9E37_79B1).wrapping_add(n << 20) & 0xFF_FFFF;
    }
    shared.gdi.surfaces.insert(TOP, surface);
    shared
}

impl Desk {
    /// The browser, and Notepad over its middle; one frame shown.
    fn new() -> Self {
        let background = Surface { pixels: vec![0x20_4060; (SCREEN.0 * SCREEN.1) as usize], ..Surface::new(SCREEN.0, SCREEN.1, 24) };
        let programs = vec![program(1, Rect::new(0, 0, 1920, 1032)), program(2, Rect::sized(400, 200, 800, 600))];
        let mut framebuffer = vec![0u32; (SCREEN.0 * SCREEN.1) as usize];
        let screen = present::ScreenCopy::new(framebuffer.as_mut_ptr(), SCREEN.0 as usize, SCREEN.1 as usize, SCREEN.0 as usize, true);
        let mut desk = Self { programs, background, frame: Surface::new(SCREEN.0, SCREEN.1, 24), copies: SurfaceCopies::default(), tracker: damage::Tracker::new(), screen, framebuffer, now_us: 5_000_000 };
        desk.frame();
        desk
    }

    /// Program `id` draws a picture of `rect` in its window, each of its
    /// pixels another than before, and says where or (as any other
    /// drawing) does not.
    fn draw(&mut self, id: usize, rect: Rect, says: bool) {
        let shared = &mut self.programs[id];
        let surface = shared.gdi.surfaces.get_mut(&TOP).unwrap();
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                surface.pixels[(y * surface.width + x) as usize] ^= 0x01_0101;
            }
        }
        let count = shared.gui.mark_drawn();
        if says {
            shared.gdi.drawn_parts.note(count, TOP, rect);
        }
    }

    fn pieces(&self) -> Vec<((i32, i32), Vec<Rect>, WindowShot)> {
        let of = |shared: &SharedState| {
            let (window, surface) = (&shared.gui.windows[0], &shared.gdi.surfaces[&TOP]);
            ((window.x, window.y), shown_rects(window, surface.width, surface.height), shoot_window_at(shared, TOP, self.now_us).unwrap())
        };
        self.programs.iter().map(of).collect()
    }

    /// The next frame, as the desktop draws one for its programs alone.
    fn frame(&mut self) -> Cost {
        self.now_us += frames::IDLE_PERIOD_US;
        let pieces = self.pieces();
        let mut windows = Vec::new();
        for (id, (shared, (at, place, shot))) in self.programs.iter().zip(&pieces).enumerate() {
            let surface = &shared.gdi.surfaces[&TOP];
            let drawn = shared.gui.drawn();
            let changed = self.copies.update(id as u64, TOP, &shared.gdi.drawn_parts, drawn, self.now_us, surface, &shot.reads(surface.bounds(), true));
            windows.push(damage::Seen {
                window: (id as u64, TOP),
                at: *at,
                place: place.clone(),
                drawn,
                copied: changed.any(),
                part: damage::part_of(&changed, *at, false),
                plain: damage::copied_only(shot, false),
                stretched: false,
                caret: shot.caret().cloned(),
            });
        }
        self.copies.sweep();
        self.tracker.only_programs(true);
        let part = self.tracker.plan(self.now_us, damage::Scene { screen: SCREEN, windows, exact: true });
        let within = part.clone().unwrap_or_else(|| Region::from_rect(self.frame.bounds()));
        let covered: Vec<Rect> = pieces.iter().flat_map(|(_, place, _)| place.iter().copied()).collect();
        let mut composed = 0;
        for (id, (at, _, shot)) in pieces.iter().enumerate() {
            composed += shot.compose_within(self.copies.get(id as u64, TOP).unwrap(), &mut self.frame, at.0, at.1, &within);
        }
        composed += damage::copy_uncovered_within(&mut self.frame, &self.background, &covered, &within);
        let sent = match &part {
            Some(part) => self.screen.show_within(&self.frame, part, NO_POINTER, Shape::Arrow.into()),
            None => self.screen.show(&self.frame, NO_POINTER, Shape::Arrow.into()),
        };
        self.assert_as_whole();
        Cost { copied: self.copies.take_pixels() as usize, composed, compared: sent.compared, sent: sent.pixels }
    }

    /// The frame, the screen's copy and the framebuffer are what the
    /// programs' surfaces composed from nothing give.
    fn assert_as_whole(&self) {
        let mut whole = self.background.clone();
        for (shared, (at, _, shot)) in self.programs.iter().zip(self.pieces()) {
            shot.compose(&shared.gdi.surfaces[&TOP], &mut whole, at.0, at.1, true);
        }
        assert!(whole.pixels == self.frame.pixels, "the frame differs from a whole one");
        assert!(present::SHOWN.lock().unwrap().pixels == whole.pixels, "the screen's copy");
        assert!(self.framebuffer == whole.pixels, "the framebuffer");
    }

    /// Notepad's caret, at (10, 20) of its window, on from `since`.
    fn caret(&mut self, since: u64) {
        let gui = &mut self.programs[NOTEPAD].gui;
        gui.caret = (TOP, 10, 20, 2, 16, true);
        gui.caret_since = since;
        gui.caret_blink = 200;
    }
}

const SMALL: usize = 64 * 64;
const BROWSERS: usize = 1920 * 1032;
const WHOLE: usize = 1920 * 1080;

#[test]
fn a_small_picture_costs_its_own_pixels_at_every_stage() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    let spinner = Rect::sized(100, 100, 64, 64);
    // Drawing that does not say where, as all did before: the window
    // copied whole, and (over 70 % of the screen) a whole frame.
    desk.draw(BROWSER, spinner, false);
    let before = desk.frame();
    assert_eq!((before.copied, before.compared, before.sent), (BROWSERS, WHOLE, SMALL));
    assert_eq!(before.composed, WHOLE + 800 * 600);
    for _ in 0..5 {
        desk.draw(BROWSER, spinner, true);
        assert_eq!(desk.frame(), Cost { copied: SMALL, composed: SMALL, compared: SMALL, sent: SMALL });
    }
    // Nothing drawn: nothing.
    assert_eq!(desk.frame(), Cost::default());
}

#[test]
fn a_picture_behind_another_window_is_not_composed() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    desk.draw(BROWSER, Rect::sized(500, 300, 64, 64), true);
    assert_eq!(desk.frame(), Cost { copied: SMALL, ..Cost::default() });
    // Half under its left edge: the half that shows.
    desk.draw(BROWSER, Rect::sized(400 - 32, 300, 64, 64), true);
    assert_eq!(desk.frame(), Cost { copied: SMALL, composed: SMALL / 2, compared: SMALL / 2, sent: SMALL / 2 });
    // The window over it moves away: what was drawn meanwhile shows.
    desk.programs[NOTEPAD].gui.windows[0].x += 300;
    desk.programs[NOTEPAD].gui.mark_layer_dirty();
    let moved = desk.frame();
    assert_eq!(moved.compared, 1100 * 600, "where it was and is");
}

#[test]
fn a_caret_in_the_window_in_front_costs_its_blinks_not_the_window() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    let caret = 2 * 16;
    desk.caret(desk.now_us);
    // (The browser under Notepad is composed there too.)
    assert_eq!(desk.frame(), Cost { composed: 2 * caret, compared: caret, sent: caret, ..Cost::default() }, "it comes");
    // An animation behind, the caret on and off every 200 ms: 24 frames.
    let mut blinks = 0;
    for _ in 0..24 {
        desk.draw(BROWSER, Rect::sized(100, 100, 64, 64), true);
        let cost = desk.frame();
        assert!(cost.composed == SMALL || cost.composed == SMALL + 2 * caret, "{cost:?}");
        blinks += usize::from(cost.composed != SMALL);
    }
    assert!((3..=5).contains(&blinks), "{blinks} blinks in 0.8 s");
    // A picture under half of it: XORed there once, the rest left alone.
    desk.caret(desk.now_us);
    desk.frame();
    for _ in 0..3 {
        desk.draw(NOTEPAD, Rect::sized(11, 0, 64, 30), true);
        desk.frame();
    }
}

#[test]
fn a_program_that_duplicates_the_screen_gets_the_parts_shown() {
    // (#2754: the desktop's side of `gdi::duplicate`.)
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    let ctx = ApiContext::default();
    let mut screen = Duplicate::new(&ctx).unwrap();
    assert_eq!(screen.size(), (1920, 1080));
    let mut picture = vec![0u8; WHOLE * 4];
    let mut look = |desk: &Desk, screen: &mut Duplicate| {
        let Look::Frame(frame) = screen.look(&ctx, &mut picture) else { return None };
        let masked = Rect::new(500, 300, 520, 310);
        for (i, (p, &shown)) in picture.chunks(4).zip(&desk.frame.pixels).enumerate() {
            let hidden = frame.masked && masked.contains(i as i32 % 1920, i as i32 / 1920);
            assert_eq!(u32::from_le_bytes(p.try_into().unwrap()), 0xFF00_0000 | if hidden { 0 } else { shown }, "pixel {i}");
        }
        Some(frame)
    };
    let first = look(&desk, &mut screen).unwrap();
    assert_eq!((first.frames, first.dirty), (1, vec![Rect::new(0, 0, 1920, 1080)]));
    // A frame that shows nothing new is none; an animation's are its own.
    desk.frame();
    assert!(look(&desk, &mut screen).is_none());
    for _ in 0..2 {
        desk.draw(BROWSER, Rect::sized(100, 100, 64, 64), true);
        desk.frame();
    }
    let two = look(&desk, &mut screen).unwrap();
    assert_eq!((two.frames, two.dirty, two.pointer_at), (2, vec![Rect::sized(100, 100, 64, 64)], 0));
    // Only the pointer moves.
    desk.screen.move_pointer((50, 60), Shape::Arrow.into());
    let moved = look(&desk, &mut screen).unwrap();
    assert_eq!((moved.frames, moved.dirty.len(), moved.pointer.is_some(), moved.shape), (0, 0, true, None));
    // What captures leave out is black in them with its first frame.
    desk.screen.cover(Region::from_rect(Rect::new(500, 300, 520, 310)), false);
    desk.frame();
    let hidden = look(&desk, &mut screen).unwrap();
    assert_eq!((hidden.masked, hidden.dirty), (true, vec![Rect::new(500, 300, 520, 310)]));
    // The secure screen ends it.
    desk.screen.cover(Region::empty(), true);
    desk.frame();
    assert!(matches!(screen.look(&ctx, &mut []), Look::Lost));
}

#[test]
fn a_window_moved_over_an_animation_leaves_no_trace() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    desk.caret(desk.now_us);
    for step in 0..40 {
        desk.draw(BROWSER, Rect::sized(380 + step * 7, 180 + step * 5, 64, 64), true);
        let window = &mut desk.programs[NOTEPAD].gui.windows[0];
        (window.x, window.y) = (400 + step * 9, 200 + step * 3);
        desk.programs[NOTEPAD].gui.mark_layer_dirty();
        if step % 7 == 0 {
            desk.draw(NOTEPAD, Rect::sized(step, step, 300, 20), step % 2 == 0);
        }
        // (`frame` compares it with a whole one.)
        desk.frame();
    }
}

impl Desk {
    /// Program `id` puts its window's whole `picture` into the window
    /// again, as Firefox's BitBlt does each frame (#1785): the copy says
    /// what changed, and that is what the desktop is told.
    fn present(&mut self, id: usize, picture: &Surface) {
        let shared = &mut self.programs[id];
        let surface = shared.gdi.surfaces.get_mut(&TOP).unwrap();
        let whole = Region::from_rect(surface.bounds());
        let changed = otw_vm::win32::gfx::copy_rows::copy_rows(surface, &whole, picture, (0, 0));
        if !changed.is_empty() {
            let count = shared.gui.mark_drawn();
            shared.gdi.drawn_parts.note(count, TOP, changed);
        }
    }
}

#[test]
fn a_whole_picture_put_again_costs_its_change_at_every_stage() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    let mut picture = desk.programs[BROWSER].gdi.surfaces[&TOP].clone();
    let spin = |picture: &mut Surface, x: i32| {
        for y in 192..256 {
            for x in x..x + 64 {
                picture.pixels[(y * picture.width + x) as usize] ^= 0x01_0101;
            }
        }
    };
    // A spinner that goes along, 64 pixels a frame: where it was and is.
    for step in 0..4 {
        spin(&mut picture, 128 + 64 * step);
        desk.present(BROWSER, &picture);
        // (`frame` compares the frame, the screen and the framebuffer
        // with ones composed whole.)
        assert_eq!(desk.frame(), Cost { copied: SMALL, composed: SMALL, compared: SMALL, sent: SMALL }, "of {BROWSERS}");
    }
    // Half under Notepad's corner (at 400, 200): what shows of it.
    spin(&mut picture, 384);
    desk.present(BROWSER, &picture);
    let shows = 64 * 8 + 16 * 56;
    assert_eq!(desk.frame(), Cost { copied: SMALL, composed: shows, compared: shows, sent: shows });
    // Notepad moves off it while it spins on; then the same picture again.
    spin(&mut picture, 384);
    desk.present(BROWSER, &picture);
    desk.programs[NOTEPAD].gui.windows[0].x += 300;
    desk.programs[NOTEPAD].gui.mark_layer_dirty();
    assert_eq!(desk.frame().copied, SMALL);
    desk.present(BROWSER, &picture);
    assert_eq!(desk.frame(), Cost::default(), "nothing changed: nothing");
}
