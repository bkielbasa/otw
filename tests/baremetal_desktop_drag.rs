//! What one step of a window dragged costs the desktop (#1770), on the
//! host: the kernel's own frame code (`baremetal/src/desktop/damage.rs`,
//! `present.rs`, `frames.rs`: the kernel crate itself only builds for bare
//! metal) with the shell and the window composer it uses, on a 1920x1080
//! screen with the taskbar, an 800x600 window dragged and three others.
//! The tests count pixels, never time; `OTW_DRAG_BENCH=1` also prints the
//! milliseconds a step takes composed whole and in part (run with
//! `--release -- --nocapture`).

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

use otw_vm::shell::{Button, Layer, Moved, Shell, Task};
use otw_vm::win32::cursor::Shape;
use otw_vm::win32::gdi::stretched::{self, StretchedWindows};
use otw_vm::win32::gdi::{shoot_window, Changed, SurfaceCopies, WindowShot};
use otw_vm::win32::gfx::{Rect, Region, Surface};
use otw_vm::win32::user::shown_rects;
use otw_vm::win32::{GuestWindow, SharedState};

const SCREEN: (i32, i32) = (1920, 1080);
const TOP: u32 = 0x10;
/// Off the screen: the pointer's own pixels are not what is counted.
const NO_POINTER: (i32, i32) = (-500, -500);

/// The screen copy is one for the whole kernel: one test at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What a frame did.
#[derive(Clone, Copy, Debug, Default)]
struct Cost {
    /// Composed in part, not whole.
    part: bool,
    /// Pixels written into the frame for the windows and the background
    /// (the shell's layers come over them).
    composed: usize,
    sent: present::Sent,
}

/// A window as a frame takes it from its program.
struct Piece {
    program: u64,
    at: (i32, i32),
    place: Vec<Rect>,
    shot: WindowShot,
    stretch: Option<u32>,
    drawn: u64,
    changed: Changed,
}

impl Piece {
    fn of(program: usize, shared: &SharedState, stretch: Option<u32>, drawn: u64) -> Self {
        let (window, surface) = (&shared.gui.windows[0], &shared.gdi.surfaces[&TOP]);
        let place = shown_rects(window, surface.width, surface.height);
        let (at, place) = match stretch {
            Some(dpi) => stretched::place(window.x, window.y, &place, dpi),
            None => ((window.x, window.y), place),
        };
        Piece { program: program as u64, at, place, shot: shoot_window(shared, TOP).unwrap(), stretch, drawn, changed: Changed::Nothing }
    }
}

/// The desktop's frame state, as `Desktop` keeps it.
struct Desk {
    /// The scale program 1's window is stretched by: it knows nothing of
    /// DPI (#1771).
    stretch: Option<u32>,
    stretched: StretchedWindows,
    counters: frames::Counters,
    shell: Shell,
    tasks: Vec<Task>,
    /// Back to front, the dragged one last.
    programs: Vec<SharedState>,
    background: Surface,
    frame: Surface,
    copies: SurfaceCopies,
    tracker: damage::Tracker,
    screen: present::ScreenCopy,
    framebuffer: Vec<u32>,
    now_us: u64,
}

fn program(n: u32, x: i32, y: i32, width: i32, height: i32) -> SharedState {
    let mut shared = SharedState::default();
    shared.gui.windows.push(GuestWindow { hwnd: TOP, x, y, width, height, visible: true, style: 0x00CF_0000, title: format!("Window {n}"), ..GuestWindow::default() });
    let mut surface = Surface::new(width, height, 24);
    // (No two rows or columns alike: a pixel in the wrong place shows.)
    for (i, p) in surface.pixels.iter_mut().enumerate() {
        *p = (i as u32).wrapping_mul(0x9E37_79B1).wrapping_add(n << 20) & 0xFF_FFFF;
    }
    shared.gdi.surfaces.insert(TOP, surface);
    shared
}

impl Desk {
    fn new() -> Self {
        // (The taskbar's clock: five seconds past a minute, so that no
        // frame of a test shows another minute than the one before.)
        otw_vm::win32::clock::set_now_us(1_767_268_805_000_000);
        let mut shell = Shell::new(None, Vec::new());
        shell.set_screen(SCREEN.0, SCREEN.1);
        let mut background = Surface::new(SCREEN.0, SCREEN.1, 24);
        shell.paint(&mut background, Layer::Background, &[]);
        let programs = vec![program(1, 1000, 60, 640, 480), program(2, 300, 430, 700, 500), program(3, 1250, 500, 500, 400), program(4, 60, 40, 800, 600)];
        let tasks = (1..=4).map(|n| Task { label: format!("Window {n}"), active: n == 4, window: (n, TOP), ..Task::default() }).collect();
        let mut framebuffer = vec![0u32; (SCREEN.0 * SCREEN.1) as usize];
        let screen = present::ScreenCopy::new(framebuffer.as_mut_ptr(), SCREEN.0 as usize, SCREEN.1 as usize, SCREEN.0 as usize, true);
        Self { stretch: None, stretched: StretchedWindows::default(), counters: frames::Counters::new(), shell, tasks, programs, background, frame: Surface::new(SCREEN.0, SCREEN.1, 24), copies: SurfaceCopies::default(), tracker: damage::Tracker::new(), screen, framebuffer, now_us: 5_000_000 }
    }

    /// The dragged window goes to (x, y), as its program's move loop
    /// places it.
    fn move_to(&mut self, x: i32, y: i32) {
        let gui = &mut self.programs[3].gui;
        (gui.windows[0].x, gui.windows[0].y) = (x, y);
        gui.mark_dirty();
    }

    /// The windows, back to front, with the desktop's copies of their
    /// surfaces brought up to date.
    fn take(&mut self) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for (id, shared) in self.programs.iter().enumerate() {
            let surface = &shared.gdi.surfaces[&TOP];
            let mut piece = Piece::of(id, shared, self.stretch.filter(|_| id == 0), shared.gui.drawn());
            piece.changed = self.copies.update(id as u64, TOP, &shared.gdi.drawn_parts, piece.drawn, self.now_us, surface, &piece.shot.reads(surface.bounds(), true));
            pieces.push(piece);
        }
        self.copies.sweep();
        pieces
    }

    /// A whole frame into `frame`, as the desktop composes one: every
    /// window, the background where none is, the shell's layers over
    /// them. How many pixels the windows and the background were.
    fn compose_whole(&self, frame: &mut Surface, stretched: &mut StretchedWindows, pieces: &[Piece]) -> usize {
        let mut covered = Vec::new();
        let mut composed = 0;
        for piece in pieces {
            let surface = self.copies.get(piece.program, TOP).unwrap();
            match piece.stretch {
                Some(dpi) => stretched.compose(piece.program, TOP, piece.shot.clone(), surface, frame, piece.at.0, piece.at.1, dpi, &piece.place),
                None => drop(piece.shot.clone().compose(surface, frame, piece.at.0, piece.at.1, true)),
            }
            composed += damage::area(&Region { rects: piece.place.clone() }.intersect_rect(&frame.bounds()));
            covered.extend(piece.place.iter().copied());
        }
        let spans: Vec<(i32, i32, i32, i32)> = covered.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect();
        damage::copy_uncovered(frame, &self.background, &spans);
        composed += damage::area(&Region::from_rect(frame.bounds()).subtract(&Region { rects: covered }));
        self.shell.paint(frame, Layer::Foreground, &self.tasks);
        self.shell.paint(frame, Layer::Top, &self.tasks);
        composed
    }

    /// The part `within` of a frame, as the desktop composes it.
    fn compose_part(&mut self, pieces: &[Piece], within: &Region) -> usize {
        let (parts, open) = self.tracker.layout(within);
        let mut composed = damage::copy_background(&mut self.frame, &self.background, &open);
        for (piece, part) in pieces.iter().zip(&parts) {
            let surface = self.copies.get(piece.program, TOP).unwrap();
            composed += self.stretched.compose_within(piece.program, TOP, &piece.shot, surface, &piece.changed, &mut self.frame, piece.at, piece.stretch, &piece.place, part);
        }
        self.stretched.sweep();
        self.shell.paint_within(&mut self.frame, Layer::Foreground, &self.tasks, within.clone());
        self.shell.paint_within(&mut self.frame, Layer::Top, &self.tasks, within.clone());
        composed
    }

    /// One frame, 16.7 ms after the last: drawn for the programs alone
    /// (`only_programs`) or for the shell too; composed in part when the
    /// kernel's tracker says so (`partial` false: always whole, as before).
    fn frame(&mut self, only_programs: bool, partial: bool) -> Cost {
        self.now_us += 16_667;
        let pieces = self.take();
        let scene = damage::Scene {
            screen: SCREEN,
            windows: pieces
                .iter()
                .map(|p| damage::Seen::of((p.program, TOP), p.at, &p.place, p.drawn, &p.changed, &p.shot, p.stretch, None))
                .collect(),
            exact: true,
        };
        self.tracker.only_programs(only_programs && partial);
        let cost = match self.tracker.plan(self.now_us, scene) {
            Some(within) => {
                let composed = self.compose_part(&pieces, &within);
                let sent = self.screen.show_within(&self.frame, &within, NO_POINTER, Shape::Arrow.into());
                Cost { part: true, composed, sent }
            }
            None => {
                let mut frame = core::mem::replace(&mut self.frame, Surface::new(0, 0, 24));
                let mut stretched = core::mem::take(&mut self.stretched);
                let composed = self.compose_whole(&mut frame, &mut stretched, &pieces);
                (self.frame, self.stretched) = (frame, stretched);
                self.stretched.sweep();
                let sent = self.screen.show(&self.frame, NO_POINTER, Shape::Arrow.into());
                Cost { part: false, composed, sent }
            }
        };
        self.counters.frame(self.now_us, [0; 7], cost.sent.pixels);
        if cost.part {
            self.counters.part_frame();
        }
        cost
    }

    /// The frame, the screen's copy and the framebuffer are what a whole
    /// frame composed from nothing gives, the shell's windows drawn again.
    fn assert_as_whole(&mut self, step: usize) {
        let pieces: Vec<Piece> = self.programs.iter().enumerate().map(|(id, shared)| Piece::of(id, shared, self.stretch.filter(|_| id == 0), 0)).collect();
        let mut whole = Surface::new(SCREEN.0, SCREEN.1, 24);
        self.shell.window_changed();
        self.compose_whole(&mut whole, &mut StretchedWindows::default(), &pieces);
        assert!(whole.pixels == self.frame.pixels, "step {step}: the frame composed in part differs from a whole one");
        assert!(present::SHOWN.lock().unwrap().pixels == whole.pixels, "step {step}: the screen's copy");
        assert!(self.framebuffer == whole.pixels, "step {step}: the framebuffer");
    }
}

/// Where the dragged window is at step `i` of the drag: across the screen
/// and down, over the other windows, 14 pixels a frame (840 a second).
fn drag_point(i: usize) -> (i32, i32) {
    (60 + 14 * i as i32, 40 + 5 * i as i32)
}

#[test]
fn a_drag_step_composes_and_sends_only_where_the_window_was_and_is() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    let first = desk.frame(false, true);
    assert!(!first.part, "the first frame is whole");
    assert_eq!(first.sent.compared, 1920 * 1080);
    desk.assert_as_whole(0);
    let whole = (SCREEN.0 * SCREEN.1) as usize;
    for step in 1..=8 {
        let (x, y) = drag_point(step);
        desk.move_to(x, y);
        let cost = desk.frame(true, true);
        assert!(cost.part, "step {step}: no whole-screen compose for a small move");
        // The window is 800x600 less its frame's invisible border; it
        // moved 14 across and 5 down: what it was and is, no more.
        let limit = (800 + 14) * (600 + 5);
        assert!(cost.sent.compared <= limit, "step {step}: {} pixels looked at", cost.sent.compared);
        assert!(cost.sent.pixels <= cost.sent.compared && cost.sent.pixels > 400_000, "step {step}: {} pixels sent", cost.sent.pixels);
        // (Where two windows overlap inside the part, the one in front is.)
        assert_eq!(cost.composed, cost.sent.compared, "step {step}: each pixel once");
        assert!(cost.composed * 3 < whole, "step {step}: under a third of the screen");
        desk.assert_as_whole(step);
    }
    // Nothing changed: nothing composed, nothing looked at.
    let idle = desk.frame(true, true);
    assert!(idle.part);
    assert_eq!((idle.composed, idle.sent.compared, idle.sent.pixels), (0, 0, 0));
    // The shell changed (its clock, a menu): a whole frame.
    let shell = desk.frame(false, true);
    assert!(!shell.part);
    assert_eq!(shell.sent.compared, whole);
    assert_eq!(shell.sent.pixels, 0, "and nothing of it differs");
    // A program drew in its window where it is: that window alone.
    desk.programs[1].gdi.surfaces.get_mut(&TOP).unwrap().pixels[700 * 250 + 350] ^= 0xFF_FFFF;
    desk.programs[1].gui.mark_dirty();
    let drew = desk.frame(true, true);
    assert!(drew.part);
    assert!(drew.sent.compared <= 700 * 500 && drew.sent.pixels == 1, "{drew:?}");
    desk.assert_as_whole(100);
}

/// Settings dragged at 125 % over the window of a program that knows
/// nothing of DPI (#2517): that window, only stretched, made every frame a
/// whole one, and the About page said "0 in part" of a second of them.
#[test]
fn settings_dragged_over_a_stretched_window_is_composed_in_part_and_counted_so() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    desk.stretch = Some(120);
    desk.shell.open_settings_home();
    let caption = desk.shell.settings().map(|w| w.on_screen(w.caption_rect())).unwrap();
    let from = (caption.left + 200, (caption.top + caption.bottom) / 2);
    desk.shell.pointer_move(from.0, from.1);
    desk.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    assert!(!desk.frame(false, true).part);
    let settings = desk.shell.settings().unwrap().rect;
    let limit = ((settings.width() + 12) * (settings.height() + 4)) as usize;
    desk.stretched.take_filtered();
    // (A second of frames from its start: 59, the first of them whole.)
    for step in 1..=58 {
        let at = (from.0 + 12 * (step % 9), from.1 + 4 * (step % 9));
        match desk.shell.pointer_moved(at.0, at.1) {
            Moved::Window(was, is) => desk.tracker.window_moved(was, is),
            other => panic!("{other:?}"),
        }
        let cost = desk.frame(true, true);
        assert!(cost.part, "step {step}");
        if step % 9 != 0 {
            assert!(cost.sent.compared <= limit, "step {step}: {cost:?}, at most {limit}");
        }
        if step % 20 == 0 {
            desk.assert_as_whole(step as usize);
        }
    }
    assert_eq!(desk.stretched.take_filtered(), 0, "its picture was kept, not stretched again");
    let second = desk.counters.last_second(6_000_000);
    assert_eq!((second.frames, second.part), (59, 58), "{second:?}");
    let text = frames::describe((1920, 1080), "write-combining", &second, None);
    assert!(text.contains("last second: 59 frames (58 in part)"), "{text}");
    // The program draws in it: stretched again, in part.
    desk.shell.pointer_up(from.0, from.1, Button::Left, false);
    desk.frame(false, true);
    assert!(desk.frame(true, true).part);
    assert_eq!(desk.stretched.take_filtered(), 0);
    desk.programs[0].gdi.surfaces.get_mut(&TOP).unwrap().pixels[640 * 200 + 300] ^= 0xFF_FFFF;
    desk.programs[0].gui.mark_dirty();
    assert!(desk.frame(true, true).part);
    assert!(desk.stretched.take_filtered() > 0);
    desk.assert_as_whole(100);
}

#[test]
fn a_whole_frame_is_what_every_step_cost_before() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = Desk::new();
    desk.frame(false, false);
    let whole = (SCREEN.0 * SCREEN.1) as usize;
    let (x, y) = drag_point(1);
    desk.move_to(x, y);
    let cost = desk.frame(true, false);
    assert!(!cost.part);
    // Every pixel of the screen composed (and more: the windows overlap),
    // every pixel compared, the window's sent.
    assert!(cost.composed >= whole, "{cost:?}");
    assert_eq!(cost.sent.compared, whole);
    assert!(cost.sent.pixels > 400_000 && cost.sent.pixels <= (800 + 14) * (600 + 5), "{cost:?}");
}

#[test]
fn the_shell_s_layers_painted_in_a_part_are_as_painted_whole() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let desk = Desk::new();
    // Over the taskbar's buttons, its clock and a corner of the screen.
    let part = Region { rects: vec![Rect::new(0, 1000, 700, 1080), Rect::new(1500, 900, 1920, 1080), Rect::new(900, 1030, 1100, 1060)] };
    let mut whole = desk.background.clone();
    desk.shell.paint(&mut whole, Layer::Foreground, &desk.tasks);
    desk.shell.paint(&mut whole, Layer::Top, &desk.tasks);
    assert!(whole.pixels != desk.background.pixels, "the taskbar is painted");
    let mut clipped = desk.background.clone();
    desk.shell.paint_within(&mut clipped, Layer::Foreground, &desk.tasks, part.clone());
    desk.shell.paint_within(&mut clipped, Layer::Top, &desk.tasks, part.clone());
    for y in 0..SCREEN.1 {
        for x in 0..SCREEN.0 {
            let i = (y * SCREEN.0 + x) as usize;
            let want = if part.contains(x, y) { whole.pixels[i] } else { desk.background.pixels[i] };
            assert_eq!(clipped.pixels[i], want, "({x}, {y})");
        }
    }
}

fn seen(window: u32, x: i32, drawn: u64) -> damage::Seen {
    damage::Seen { window: (1, window), at: (x, 10), place: vec![Rect::sized(x, 10, 100, 50)], drawn, copied: false, part: None, solid: true, hung: false, in_parts: true, stretched: false, caret: None, dress: Default::default() }
}

/// A caret 2 by 12 at (5, 6) of its window's surface.
fn caret() -> otw_vm::win32::caret::Shot {
    otw_vm::win32::caret::Shot { rect: Rect::sized(5, 6, 2, 12), clip: Region::from_rect(Rect::sized(0, 0, 100, 50)), look: Default::default() }
}

fn scene(windows: Vec<damage::Seen>) -> damage::Scene {
    damage::Scene { screen: (800, 600), windows, exact: true }
}

#[test]
fn only_what_the_programs_moved_or_drew_is_a_part_and_anything_else_is_whole() {
    let two = || vec![seen(1, 20, 7), seen(2, 300, 7)];
    let planned = |before: damage::Scene, now: damage::Scene| {
        let mut tracker = damage::Tracker::new();
        tracker.plan(1_000, before);
        tracker.only_programs(true);
        tracker.plan(18_000, now)
    };
    assert_eq!(planned(scene(two()), scene(two())), Some(Region::empty()), "nothing changed");
    // A window moved: where it was and is, each pixel once.
    let moved = planned(scene(two()), scene(vec![seen(1, 30, 8), seen(2, 300, 7)])).unwrap();
    assert_eq!(moved.bounds(), Rect::new(20, 10, 130, 60));
    assert_eq!(damage::area(&moved), 110 * 50);
    // It drew: itself.
    let drew = planned(scene(two()), scene(vec![seen(1, 20, 7), seen(2, 300, 9)])).unwrap();
    assert_eq!(drew.bounds(), Rect::sized(300, 10, 100, 50));
    // The desktop's copy of its surface was made again (a second old).
    let copied = planned(scene(two()), scene(vec![damage::Seen { copied: true, ..seen(1, 20, 7) }, seen(2, 300, 7)])).unwrap();
    assert_eq!(copied.bounds(), Rect::sized(20, 10, 100, 50));
    // The caret went: its pixels; of a stretched window, whose picture has
    // it, the window (`baremetal_desktop_parts.rs` has the rest).
    let with_caret = |stretched| damage::Seen { stretched, caret: Some(caret()), ..seen(1, 20, 7) };
    let went = planned(scene(vec![with_caret(false), seen(2, 300, 7)]), scene(two())).unwrap();
    assert_eq!(went.bounds(), Rect::sized(25, 16, 2, 12));
    let still = vec![damage::Seen { stretched: true, ..seen(1, 20, 7) }, seen(2, 300, 7)];
    let went = planned(scene(vec![with_caret(true), seen(2, 300, 7)]), scene(still)).unwrap();
    assert_eq!(went.bounds(), Rect::sized(20, 10, 100, 50));
    // Off the screen's edge: only what is on it.
    let edge = planned(scene(two()), scene(vec![seen(1, 20, 7), seen(2, 750, 8)])).unwrap();
    assert_eq!(edge.bounds(), Rect::new(300, 10, 800, 60));
    // Whole: a window came, went or changed places; the part touches one
    // that is only composed whole (washed out); a frame with more than the
    // windows in it; another screen.
    assert_eq!(planned(scene(two()), scene(vec![seen(1, 20, 7)])), None);
    assert_eq!(planned(scene(two()), scene(vec![seen(2, 300, 7), seen(1, 20, 7)])), None);
    let washed = |x: i32| damage::Seen { hung: true, solid: false, in_parts: false, ..seen(1, x, 7) };
    assert_eq!(planned(scene(two()), scene(vec![washed(20), seen(2, 300, 7)])), None);
    // It answers again: where it is; and one that stays washed out leaves
    // the others theirs, over it and beside it.
    assert_eq!(planned(scene(vec![washed(20), seen(2, 300, 7)]), scene(two())).unwrap().bounds(), Rect::sized(20, 10, 100, 50));
    for x in [20, 300] {
        assert_eq!(planned(scene(vec![washed(x), seen(2, 300, 7)]), scene(vec![washed(x), seen(2, 300, 8)])).unwrap().bounds(), Rect::sized(300, 10, 100, 50));
    }
    assert_eq!(planned(scene(vec![washed(250), seen(2, 300, 7)]), scene(vec![washed(250), seen(2, 310, 8)])), None, "uncovered");
    assert_eq!(planned(damage::Scene { exact: false, ..scene(two()) }, scene(two())), None);
    assert_eq!(planned(scene(two()), damage::Scene { exact: false, ..scene(two()) }), None);
    assert_eq!(planned(scene(two()), damage::Scene { screen: (1024, 768), ..scene(two()) }), None);
    // Most of the screen: that much of it.
    let big = |x: i32| damage::Seen { place: vec![Rect::sized(x, 0, 700, 600)], ..seen(1, x, x as u64) };
    assert_eq!(damage::area(&planned(scene(vec![big(0)]), scene(vec![big(40)])).unwrap()), 740 * 600);
}

#[test]
fn a_frame_for_the_shell_and_one_frame_a_second_are_whole() {
    let two = || scene(vec![seen(1, 20, 7), seen(2, 300, 7)]);
    let mut tracker = damage::Tracker::new();
    tracker.only_programs(true);
    assert_eq!(tracker.plan(1_000_000, two()), None, "the first frame");
    // Not told that only the programs changed: whole (and told once is
    // not told for the frame after).
    assert_eq!(tracker.plan(1_017_000, two()), None);
    tracker.only_programs(true);
    assert_eq!(tracker.plan(1_034_000, two()), Some(Region::empty()));
    assert_eq!(tracker.plan(1_051_000, two()), None);
    // A second after the last whole one: whole, whatever changed.
    let mut whole = 0;
    for frame in 0..120u64 {
        tracker.only_programs(true);
        whole += u32::from(tracker.plan(1_068_000 + frame * 16_667, two()).is_none());
    }
    assert_eq!(whole, 2, "two seconds of frames: one whole frame a second");
    // The screenshot overlay was in the frame: the next is whole.
    tracker.only_programs(true);
    assert!(tracker.plan(3_100_000, two()).is_some());
    tracker.forget();
    tracker.only_programs(true);
    assert_eq!(tracker.plan(3_117_000, two()), None);
}

/// `OTW_DRAG_BENCH=1`: the milliseconds a drag step takes composed whole
/// (as every frame was) and in part, the best of three runs of 60 steps.
/// Asserts nothing: time is the host's.
#[test]
fn drag_benchmark() {
    if std::env::var("OTW_DRAG_BENCH").is_err() {
        return;
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    for partial in [false, true] {
        let mut best = f64::MAX;
        let mut last = Cost::default();
        let (mut composed, mut compared, mut sent) = (0, 0, 0);
        for _ in 0..3 {
            let mut desk = Desk::new();
            desk.frame(false, partial);
            (composed, compared, sent) = (0, 0, 0);
            let started = std::time::Instant::now();
            for step in 1..=60 {
                let (x, y) = drag_point(step);
                desk.move_to(x, y);
                // (The 60th is the one whole frame a second.)
                last = desk.frame(true, partial);
                composed += last.composed;
                compared += last.sent.compared;
                sent += last.sent.pixels;
            }
            best = best.min(started.elapsed().as_secs_f64() * 1000.0 / 60.0);
        }
        println!(
            "drag step, {}: {best:.3} ms; pixels composed {}, compared {}, sent to the framebuffer {} (averages of 60 steps; the last step in part: {})",
            if partial { "in part" } else { "whole" },
            composed / 60,
            compared / 60,
            sent / 60,
            last.part
        );
    }
}
