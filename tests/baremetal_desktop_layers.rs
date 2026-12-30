//! What a small change costs the desktop when the windows are not simply
//! copied (#2995), counted in pixels on the host: the kernel's own
//! `damage.rs`, `present.rs` and `frames.rs` with the window composer and
//! the shell. A browser whose caption is DWM glass, a 3D view (a layer over
//! its window) behind it, a see-through popup, a layered, a shaped and a
//! stretched window, one washed out, a program whose lock is busy, a notice
//! of the shell's over them and the pointer. Random changes (seeded) are
//! composed in part and compared, each frame, with the screen composed
//! whole from nothing, as the desktop composes one.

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

use otw_vm::shell::taskmgr::{ghost, Ghost};
use otw_vm::shell::{notice, Layer, Shell};
use otw_vm::win32::cursor::{Pointer, Shape};
use otw_vm::win32::gdi::duplicate::{Duplicate, Look};
use otw_vm::win32::gdi::stretched::{self, StretchedWindows};
use otw_vm::win32::gdi::{put_behind, shoot_window_at, show_hosted, Changed, SurfaceCopies, WindowShot};
use otw_vm::win32::gfx::{Rect, Region, Surface};
use otw_vm::win32::see_through::{Glass, Layering, LWA_ALPHA, WS_EX_LAYERED};
use otw_vm::win32::user::shown_rects;
use otw_vm::win32::{ApiContext, GuestWindow, SharedState};

const TOP: u32 = 0x10;
const CHILD: u32 = 0x20;
const POPUP: u32 = 0x8000_0000;
/// WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX.
const FRAMED: u32 = 0x00CF_0000;
const OFF: (i32, i32) = (-500, -500);

// The windows, back to front.
const SLICER: usize = 0;
const STRETCHED: usize = 1;
const BROWSER: usize = 2;
const SHAPED: usize = 3;
const LAYERED: usize = 4;
const MENU: usize = 5;
/// What STRETCHED is stretched by.
const DPI: u32 = 120;

/// The screen copy is one for the whole kernel: one test at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Random(u64);

impl Random {
    /// 0 to `n` - 1.
    fn below(&mut self, n: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % n as u64) as i32
    }

    fn one_in(&mut self, n: i32) -> bool {
        self.below(n) == 0
    }

    /// A rectangle inside `w` by `h`, `most` a side at most.
    fn rect(&mut self, w: i32, h: i32, most: i32) -> Rect {
        let (rw, rh) = (1 + self.below(most.min(w)), 1 + self.below(most.min(h)));
        Rect::sized(self.below(w - rw + 1), self.below(h - rh + 1), rw, rh)
    }
}

/// The picture over a program's window, another process's or a 3D view.
struct Picture {
    at: (i32, i32),
    size: (i32, i32),
    pixels: Vec<u32>,
    alpha: bool,
}

struct Program {
    shared: SharedState,
    picture: Option<Picture>,
    hung: bool,
    /// Its lock is busy: the desktop draws what it last took.
    busy: bool,
}

/// A window as the desktop took it.
#[derive(Clone)]
struct Piece {
    at: (i32, i32),
    place: Vec<Rect>,
    shot: WindowShot,
    stretch: Option<u32>,
    drawn: u64,
    changed: Changed,
    washed: Option<Ghost>,
    /// Its surface then (the desktop has its own copy of it).
    surface: Surface,
}

/// Pixels one frame took at each stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cost {
    copied: usize,
    composed: usize,
    compared: usize,
    sent: usize,
    /// The pointer was drawn again.
    pointer: bool,
}

struct Desk {
    screen_size: (i32, i32),
    programs: Vec<Program>,
    shell: Shell,
    background: Surface,
    frame: Surface,
    copies: SurfaceCopies,
    stretched: StretchedWindows,
    tracker: damage::Tracker,
    screen: present::ScreenCopy,
    framebuffer: Vec<u32>,
    pointer: (i32, i32),
    taken: Vec<Piece>,
    now_us: u64,
    parts: usize,
}

/// A program with a window at `rect`, no two of its pixels alike.
fn program(n: u32, rect: Rect, look: impl FnOnce(&mut GuestWindow)) -> Program {
    let mut window = GuestWindow { hwnd: TOP, x: rect.left, y: rect.top, width: rect.width(), height: rect.height(), visible: true, style: POPUP, title: format!("Window {n}"), ..GuestWindow::default() };
    look(&mut window);
    let glass = window.glass.is_some();
    let mut shared = SharedState::default();
    let child = GuestWindow { hwnd: CHILD, parent: TOP, width: rect.width(), height: rect.height(), visible: true, style: 0x4000_0000, ..GuestWindow::default() };
    shared.gui.windows.extend([window, child]);
    let mut surface = if glass { Surface::with_alpha(rect.width(), rect.height()) } else { Surface::new(rect.width(), rect.height(), 24) };
    let keep = if glass { u32::MAX } else { 0xFF_FFFF };
    for (i, p) in surface.pixels.iter_mut().enumerate() {
        *p = (i as u32).wrapping_mul(0x9E37_79B1).wrapping_add(n << 20) & keep;
    }
    shared.gdi.surfaces.insert(TOP, surface);
    Program { shared, picture: None, hung: false, busy: false }
}

impl Program {
    fn with_picture(mut self, at: (i32, i32), size: (i32, i32), alpha: bool) -> Self {
        let pixels = (0..(size.0 * size.1) as u32).map(|i| i.wrapping_mul(0x85EB_CA6B)).collect();
        self.picture = Some(Picture { at, size, pixels, alpha });
        self.show_picture();
        self
    }

    /// Its picture is shown (again).
    fn show_picture(&mut self) {
        let Some(p) = &self.picture else { return };
        let clip = Region::from_rect(self.shared.gdi.surfaces[&TOP].bounds());
        show_hosted(&mut self.shared, TOP, CHILD, 0x9000, p.at.0, p.at.1, clip, p.size.0, p.size.1, &p.pixels, p.alpha);
    }

    /// Its picture changes inside `rect` and is shown, whole as always.
    fn spin(&mut self, rect: Rect) {
        let Some(p) = &mut self.picture else { return };
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                p.pixels[(y * p.size.0 + x) as usize] ^= 0x01_0101;
            }
        }
        self.show_picture();
    }

    /// It draws in its window, saying where or not.
    fn draw(&mut self, rect: Rect, says: bool) {
        let surface = self.shared.gdi.surfaces.get_mut(&TOP).unwrap();
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                surface.pixels[(y * surface.width + x) as usize] ^= 0x01_0101;
            }
        }
        let count = self.shared.gui.mark_drawn();
        if says {
            self.shared.gdi.drawn_parts.note(count, TOP, rect);
        }
    }

    fn move_by(&mut self, dx: i32, dy: i32) {
        let window = &mut self.shared.gui.windows[0];
        (window.x, window.y) = (window.x + dx, window.y + dy);
        self.shared.gui.mark_layer_dirty();
    }

    fn size(&self) -> (i32, i32) {
        let surface = &self.shared.gdi.surfaces[&TOP];
        (surface.width, surface.height)
    }
}

impl Desk {
    /// `programs` on a screen of `size`; one frame shown.
    fn new(size: (i32, i32), programs: Vec<Program>, notice: bool) -> Self {
        // (Five seconds past a minute: no frame shows another one.)
        otw_vm::win32::clock::set_now_us(1_767_268_805_000_000);
        let mut shell = Shell::new(None, Vec::new());
        shell.set_screen(size.0, size.1);
        if notice {
            shell.post_notice(notice::Notice::new(notice::App::program("NOTE.EXE"), "A notice", "Over the windows"));
            shell.tick();
        }
        let mut background = Surface::new(size.0, size.1, 24);
        shell.paint(&mut background, Layer::Background, &[]);
        let pixels = (size.0 * size.1) as usize;
        let mut framebuffer = vec![0u32; pixels];
        let screen = present::ScreenCopy::new(framebuffer.as_mut_ptr(), size.0 as usize, size.1 as usize, size.0 as usize, true);
        let mut desk = Self {
            screen_size: size,
            programs,
            shell,
            background,
            frame: Surface::new(size.0, size.1, 24),
            copies: SurfaceCopies::default(),
            stretched: StretchedWindows::default(),
            tracker: damage::Tracker::new(),
            screen,
            framebuffer,
            pointer: OFF,
            taken: Vec::new(),
            now_us: 5_000_000,
            parts: 0,
        };
        desk.frame();
        desk
    }

    /// The windows as the desktop takes them for a frame.
    fn take(&mut self) {
        let before = core::mem::take(&mut self.taken);
        for (id, program) in self.programs.iter().enumerate() {
            if let (true, Some(last)) = (program.busy, before.get(id)) {
                self.copies.keep(id as u64);
                self.taken.push(Piece { changed: Changed::Nothing, ..last.clone() });
                continue;
            }
            let shared = &program.shared;
            let (window, surface) = (&shared.gui.windows[0], &shared.gdi.surfaces[&TOP]);
            let shot = shoot_window_at(shared, TOP, self.now_us).unwrap();
            let changed = self.copies.update(id as u64, TOP, &shared.gdi.drawn_parts, shared.gui.drawn(), self.now_us, surface, &shot.reads(surface.bounds(), !program.hung));
            let place = shown_rects(window, surface.width, surface.height);
            let stretch = (id == STRETCHED).then_some(DPI);
            let (at, place) = match stretch {
                Some(dpi) => stretched::place(window.x, window.y, &place, dpi),
                None => ((window.x, window.y), place),
            };
            let washed = program.hung.then(|| Ghost::of(window));
            self.taken.push(Piece { at, place, shot, stretch, drawn: shared.gui.drawn(), changed, washed, surface: surface.clone() });
        }
        self.copies.sweep();
    }

    /// The next frame, drawn for the programs alone.
    fn frame(&mut self) -> Cost {
        self.now_us += frames::INTERACTIVE_PERIOD_US;
        self.take();
        let seen = |(id, p): (usize, &Piece)| {
            let washed = p.washed.as_ref().map(|g| Rect::sized(p.at.0, p.at.1, g.width, g.height));
            damage::Seen::of((id as u64, TOP), p.at, &p.place, p.drawn, &p.changed, &p.shot, p.stretch, washed)
        };
        let windows = self.taken.iter().enumerate().map(seen).collect();
        self.tracker.only_programs(true);
        let part = self.tracker.plan(self.now_us, damage::Scene { screen: self.screen_size, windows, exact: true });
        let pointer: Pointer = Shape::Arrow.into();
        let (composed, sent) = match &part {
            Some(within) => {
                self.parts += 1;
                let (parts, open) = self.tracker.layout(within);
                let mut composed = damage::copy_background(&mut self.frame, &self.background, &open);
                for (id, (p, part)) in self.taken.iter().zip(&parts).enumerate() {
                    let surface = self.copies.get(id as u64, TOP).unwrap();
                    composed += self.stretched.compose_within(id as u64, TOP, &p.shot, surface, &p.changed, &mut self.frame, p.at, p.stretch, &p.place, part);
                }
                self.stretched.sweep();
                self.shell.paint_within(&mut self.frame, Layer::Foreground, &[], within.clone());
                self.shell.paint_within(&mut self.frame, Layer::Top, &[], within.clone());
                (composed, self.screen.show_within(&self.frame, within, self.pointer, pointer))
            }
            None => {
                let mut frame = core::mem::replace(&mut self.frame, Surface::new(0, 0, 24));
                let mut stretched = core::mem::take(&mut self.stretched);
                self.compose_whole(&mut frame, &mut stretched, |id| self.copies.get(id as u64, TOP).unwrap());
                stretched.sweep();
                (self.frame, self.stretched) = (frame, stretched);
                ((self.screen_size.0 * self.screen_size.1) as usize, self.screen.show(&self.frame, self.pointer, pointer))
            }
        };
        Cost { copied: self.copies.take_pixels() as usize, composed, compared: sent.compared, sent: sent.pixels, pointer: sent.pointer }
    }

    /// A whole frame of the windows taken, as `Desktop::draw` composes one.
    fn compose_whole<'a>(&'a self, frame: &mut Surface, stretched: &mut StretchedWindows, surface_of: impl Fn(usize) -> &'a Surface) {
        let (mut drawn, mut ghosted, mut layers) = (Vec::<Rect>::new(), Vec::<Rect>::new(), Vec::new());
        for (id, p) in self.taken.iter().enumerate() {
            let surface = surface_of(id);
            if p.shot.shows_behind() {
                let covered: Vec<Rect> = drawn.iter().chain(&ghosted).copied().collect();
                put_behind(frame, &self.background, &p.place, &covered, &drawn, &mut layers);
            }
            let layer = match p.stretch {
                Some(dpi) => {
                    stretched.compose(id as u64, TOP, p.shot.clone(), surface, frame, p.at.0, p.at.1, dpi, &p.place);
                    None
                }
                None => p.shot.clone().compose(surface, frame, p.at.0, p.at.1, p.washed.is_none()),
            };
            drawn.extend(&p.place);
            if let Some(layer) = layer {
                layers.push((layer, p.at.0, p.at.1, drawn.len()));
            }
            if let Some(g) = &p.washed {
                let area = Rect::sized(p.at.0, p.at.1, g.width, g.height).intersect(&frame.bounds());
                let open = Region::from_rect(area).subtract(&Region { rects: drawn.clone() });
                damage::copy_background(frame, &self.background, &open);
                ghosted.extend(open.rects);
                ghost(frame, g);
            }
        }
        for (layer, x, y, after) in &layers {
            layer.draw_on(frame, *x, *y, &Region { rects: drawn[*after..].to_vec() });
        }
        let covered: Vec<(i32, i32, i32, i32)> = drawn.iter().chain(&ghosted).map(|r| (r.left, r.top, r.right, r.bottom)).collect();
        damage::copy_uncovered(frame, &self.background, &covered);
        self.shell.paint(frame, Layer::Foreground, &[]);
        self.shell.paint(frame, Layer::Top, &[]);
    }

    /// The frame, the screen's copy and the framebuffer are what the
    /// windows' own surfaces composed whole from nothing give.
    fn assert_as_whole(&self, what: &str) {
        let (w, h) = self.screen_size;
        let mut whole = Surface::new(w, h, 24);
        whole.pixels.fill(0xDE_AD00);
        self.compose_whole(&mut whole, &mut StretchedWindows::default(), |id| &self.taken[id].surface);
        let differs = self.frame.pixels.iter().zip(&whole.pixels).position(|(a, b)| a != b);
        if let Some(i) = differs {
            panic!("{what}: ({}, {}) is {:x}, whole {:x}", i as i32 % w, i as i32 / w, self.frame.pixels[i], whole.pixels[i]);
        }
        assert!(present::SHOWN.lock().unwrap().pixels == whole.pixels, "{what}: the screen's copy");
        let below = whole.pixels.clone();
        let at = |x: i32, y: i32| ((0..w).contains(&x) && (0..h).contains(&y)).then_some((y * w + x) as usize);
        let pointer: Pointer = Shape::Arrow.into();
        pointer.draw(self.pointer, |x, y| at(x, y).map_or(0, |i| below[i]), |x, y, colour| {
            if let Some(i) = at(x, y) {
                whole.pixels[i] = colour;
            }
        });
        assert!(self.framebuffer == whole.pixels, "{what}: the framebuffer");
    }
}

/// Every kind of window, over each other on a small screen.
fn every_kind() -> Vec<Program> {
    vec![
        program(1, Rect::sized(0, 0, 640, 440), |_| {}).with_picture((40, 30), (560, 380), false),
        program(2, Rect::sized(20, 40, 200, 150), |_| {}),
        program(3, Rect::sized(90, 20, 420, 330), |w| {
            w.style = FRAMED;
            w.glass = Some(Glass::Margins { left: 0, right: 0, top: 34, bottom: 0 });
        }),
        program(4, Rect::sized(300, 200, 180, 160), |w| w.region = Some(Region::round_rect(0, 0, 180, 160, 60, 60))),
        program(5, Rect::sized(60, 250, 220, 120), |w| {
            w.ex_style = WS_EX_LAYERED;
            w.layering = Some(Layering::attributes(0, 150, LWA_ALPHA));
        }),
        program(6, Rect::sized(380, 60, 160, 200), |w| w.glass = Some(Glass::Sheet)).with_picture((4, 6), (150, 180), true),
    ]
}

#[test]
fn random_changes_composed_in_part_are_as_composed_whole() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let ctx = ApiContext::default();
    for seed in [0x2995, 0x1770, 0xBEEF_CAFE] {
        let mut random = Random(seed);
        let mut desk = Desk::new((640, 480), every_kind(), true);
        desk.assert_as_whole("at first");
        let mut capture = Duplicate::new(&ctx).unwrap();
        let mut picture = vec![0u8; 640 * 480 * 4];
        assert!(matches!(capture.look(&ctx, &mut picture), Look::Frame(_)));
        const STEPS: usize = 130;
        for step in 0..STEPS {
            let mut said = format!("seed {seed:x}, step {step}:");
            for _ in 0..1 + random.below(3) {
                let id = random.below(6) as usize;
                let program = &mut desk.programs[id];
                let (w, h) = program.size();
                let what = random.below(12);
                said += &format!(" {what} of {id}");
                match what {
                    0..=3 => program.draw(random.rect(w, h, 60), true),
                    4 => program.draw(random.rect(w, h, 200), false),
                    5..=7 => {
                        for id in [SLICER, MENU] {
                            let program = &mut desk.programs[id];
                            let (w, h) = program.picture.as_ref().unwrap().size;
                            let most = if random.one_in(5) { 600 } else { 50 };
                            program.spin(random.rect(w, h, most));
                        }
                    }
                    8 => {
                        program.move_by(random.below(25) - 12, random.below(25) - 12);
                    }
                    9 => {
                        program.shared.gui.caret = (TOP, random.below(w), random.below(h), 2, 16, random.one_in(2));
                        program.shared.gui.mark_layer_dirty();
                    }
                    10 => {
                        // (The shaped one, which is washed out past its
                        // region, or a see-through one.)
                        let program = &mut desk.programs[if random.one_in(2) { SHAPED } else { LAYERED }];
                        program.hung = !program.hung && random.one_in(2);
                    }
                    _ => program.busy = !program.busy && random.one_in(2),
                }
            }
            if random.one_in(4) {
                desk.pointer = (random.below(660) - 10, random.below(500) - 10);
            }
            let shown_before = desk.frame.pixels.clone();
            desk.frame();
            desk.assert_as_whole(&said);
            // A program that captures the screen is told of every pixel
            // that changed.
            let dirty = match capture.look(&ctx, &mut picture) {
                Look::Frame(frame) => frame.dirty,
                _ => Vec::new(),
            };
            for (i, _) in shown_before.iter().zip(&desk.frame.pixels).enumerate().filter(|(_, (a, b))| a != b) {
                assert!(dirty.iter().any(|r| r.contains(i as i32 % 640, i as i32 / 640)), "{said}: ({}, {}) not told of", i % 640, i / 640);
            }
        }
        // (A window washed out is only composed whole, and one frame a
        // second is.)
        assert!(desk.parts > STEPS / 2, "seed {seed:x}: {} of {STEPS} in part", desk.parts);
    }
}

/// The issue's screen: 1920x1080, a slicer's 3D view behind a maximized
/// browser with a glass caption.
fn laptop() -> Desk {
    let slicer = program(1, Rect::sized(0, 0, 1920, 1032), |_| {}).with_picture((300, 80), (1600, 900), false);
    let stretched = program(2, Rect::sized(100, 100, 400, 300), |_| {});
    let browser = program(3, Rect::sized(-8, -8, 1936, 1048), |w| {
        w.style = FRAMED;
        w.maximized = true;
        w.glass = Some(Glass::Margins { left: 0, right: 0, top: 40, bottom: 0 });
    });
    Desk::new((1920, 1080), vec![slicer, stretched, browser], false)
}

const SMALL: usize = 80 * 80;
const ALL_SMALL: Cost = Cost { copied: SMALL, composed: SMALL, compared: SMALL, sent: SMALL, pointer: false };

#[test]
fn a_spinner_in_a_window_with_a_glass_caption_costs_its_own_pixels() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = laptop();
    let spinner = Rect::sized(900, 500, 80, 80);
    for _ in 0..4 {
        desk.programs[BROWSER].draw(spinner, true);
        assert_eq!(desk.frame(), ALL_SMALL);
    }
    // In the caption, beside the DWM's buttons.
    desk.programs[BROWSER].draw(Rect::sized(900, 10, 80, 80), true);
    assert_eq!(desk.frame(), ALL_SMALL);
    // Two far apart: both, nothing between them.
    desk.programs[BROWSER].draw(spinner, true);
    desk.programs[BROWSER].draw(Rect::sized(20, 40, 80, 80), true);
    assert_eq!(desk.frame(), Cost { copied: 2 * SMALL, composed: 2 * SMALL, compared: 2 * SMALL, sent: 2 * SMALL, pointer: false });
    // The pointer over it is drawn again with it, elsewhere it is not.
    desk.pointer = (930, 530);
    assert_eq!(desk.frame(), Cost { pointer: true, ..Cost::default() }, "it came");
    desk.programs[BROWSER].draw(spinner, true);
    assert_eq!(desk.frame(), Cost { pointer: true, ..ALL_SMALL });
    desk.programs[BROWSER].draw(Rect::sized(20, 40, 80, 80), true);
    assert_eq!(desk.frame(), ALL_SMALL);
    desk.assert_as_whole("the browser");
    // Nothing drawn, and the 3D view and the stretched window, which the
    // browser covers, going on behind it: nothing composed or shown.
    assert_eq!(desk.frame(), Cost::default());
    desk.programs[SLICER].spin(Rect::sized(0, 0, 1600, 900));
    desk.programs[STRETCHED].draw(Rect::sized(10, 10, 80, 80), true);
    assert_eq!(desk.frame(), Cost { copied: SMALL, ..Cost::default() });
    // The browser goes half off them: all of that shows.
    desk.programs[BROWSER].move_by(1000, 0);
    desk.frame();
    desk.assert_as_whole("uncovered");
    // A small part of the 3D view and of the stretched window.
    desk.programs[SLICER].spin(Rect::sized(400, 700, 80, 80));
    assert_eq!(desk.frame(), Cost { copied: 0, ..ALL_SMALL });
    desk.programs[STRETCHED].draw(Rect::sized(200, 100, 80, 80), true);
    let cost = desk.frame();
    assert!(cost.compared >= 100 * 100 && cost.compared <= 104 * 104, "stretched to 100 a side and what its edges reach: {cost:?}");
    assert_eq!((cost.copied, cost.composed), (SMALL, cost.compared));
    desk.assert_as_whole("the view and the stretched window");
}

#[test]
fn a_page_scrolled_and_a_video_cost_their_window_once() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = laptop();
    // A page under the browser's bars, all of it new.
    let page = Rect::sized(8, 100, 1920, 900);
    desk.programs[BROWSER].draw(page, true);
    let pixels = 1920 * 900;
    assert_eq!(desk.frame(), Cost { copied: pixels, composed: pixels, compared: pixels, sent: pixels, pointer: false });
    // A video, a layer over all of a window in front: its picture once,
    // nothing of the windows under it.
    desk.programs.push(program(4, Rect::sized(0, 0, 1920, 1032), |_| {}).with_picture((0, 0), (1920, 1032), false));
    desk.frame();
    desk.programs[3].spin(Rect::sized(0, 0, 1920, 1032));
    let pixels = 1920 * 1032;
    assert_eq!(desk.frame(), Cost { copied: 0, composed: pixels, compared: pixels, sent: pixels, pointer: false });
    desk.assert_as_whole("the video");
}

#[test]
fn a_whole_frame_a_second_is_told_from_one_for_a_change() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut desk = laptop();
    desk.tracker.take_whole();
    // Two seconds of a spinner: a whole frame and copies made again once a
    // second, and those said to be.
    let (mut whole, mut upkeep) = (0, 0);
    for _ in 0..120 {
        desk.programs[BROWSER].draw(Rect::sized(900, 500, 80, 80), true);
        let cost = desk.frame();
        let said = desk.copies.take_aged() | desk.tracker.upkeep();
        assert_eq!(said, cost != ALL_SMALL, "{cost:?}");
        upkeep += u32::from(said);
        whole += u32::from(cost.compared == 1920 * 1080);
    }
    assert!(whole <= 2 && (1..=4).contains(&upkeep), "{whole} whole, {upkeep} for the second");
    assert_eq!(desk.tracker.take_whole(), damage::Whole { shell: 0, windows: 0, second: whole });
}
