//! The screen's frames as a duplication gets them (#2754). What DXGI's
//! calls answer is tested with them, in `otw-win32-gfx3d`
//! (`d3d11::api::duplication`).

#[allow(unused_imports)]
use crate::platform as std;

use super::*;
use crate::win32::cursor::Shape;
use crate::win32::sync::limit_testing::{back_on_the_cpu, hold_clocks, pass, until_it_ends, Worker};
use crate::win32::sync::{nap_for_screen, Nap};
use crate::win32::GuestWindow;
use std::cell::RefCell;

const VISIBLE_POPUP: u32 = 0x9000_0000;

fn changed(rects: &[(i32, i32, i32, i32)]) -> Changed {
    let mut all = Changed::new();
    for r in rects {
        all.rect(Rect::new(r.0, r.1, r.2, r.3));
    }
    all
}

/// A screen of 8 x 4 whose pixels count from 1.
fn pixels() -> Vec<u32> {
    (1..=32).collect()
}

fn look(taken: &mut Duplicate, feed: &Feed, bgr: bool, picture: &mut [u8]) -> Look {
    taken.look_at(&Screen { feed, width: 8, height: 4, bgr, pixels: &pixels() }, picture)
}

fn taken(feed: &Feed) -> Duplicate {
    Duplicate { _taker: Taker::new().unwrap(), size: (8, 4), mode: 0, screen: feed.screen, frame: None, pointer: 0, shape: 0 }
}

fn frame(look: Look) -> Frame {
    match look {
        Look::Frame(frame) => frame,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_frames_rows_make_few_rectangles() {
    let mut all = Changed::new();
    assert!(all.is_empty());
    // Two lines of text a little apart are one, a third far below is not.
    for (y, x0, x1) in [(10, 5, 9), (11, 4, 8), (15, 6, 20), (100, 1, 2)] {
        all.row(y, x0, x1);
    }
    assert_eq!(all.boxes, [Rect::new(4, 10, 20, 16), Rect::new(1, 100, 2, 101)]);
    // However many there are, the list stays short and covers them.
    for y in 1..200 {
        all.row(y * 50, y, y + 1);
    }
    assert_eq!(all.boxes.len(), Changed::BOXES);
    assert_eq!(all.boxes.last().unwrap().bottom, 199 * 50 + 1);
}

#[test]
fn a_look_gets_what_changed_since_the_last_one() {
    let mut feed = Feed::new();
    let mut d = taken(&feed);
    let mut picture = vec![0; 8 * 4 * 4];
    let whole = Rect::new(0, 0, 8, 4);
    let first = frame(look(&mut d, &feed, true, &mut picture));
    assert_eq!((first.frames, first.dirty, first.coalesced), (1, vec![whole], false));
    // 0x00RRGGBB as B, G, R, opaque.
    assert_eq!(picture[..8], [1, 0, 0, 0xFF, 2, 0, 0, 0xFF]);
    assert!(matches!(look(&mut d, &feed, true, &mut picture), Look::Nothing));
    // Two frames, one over a part of the other: no part told twice, and
    // only those pixels are written (here of an RGB screen).
    feed.frame(changed(&[(0, 0, 2, 2)]), Region::empty(), false, 10);
    feed.frame(changed(&[(1, 1, 3, 2)]), Region::empty(), false, 20);
    picture.fill(0x77);
    let two = frame(look(&mut d, &feed, false, &mut picture));
    assert_eq!((two.frames, two.shown_at, two.coalesced), (2, 20, false));
    assert_eq!(two.dirty.iter().map(|r| r.width() * r.height()).sum::<i32>(), 5);
    assert_eq!(picture[..12], [0, 0, 1, 0xFF, 0, 0, 2, 0xFF, 0x77, 0x77, 0x77, 0x77]);
    // Too many to remember: all of it, and it says that this is more.
    for i in 0..Feed::HISTORY as u64 + 1 {
        feed.frame(changed(&[(0, 0, 1, 1)]), Region::empty(), false, 30 + i);
    }
    let many = frame(look(&mut d, &feed, true, &mut picture));
    assert_eq!((many.frames, many.dirty, many.coalesced), (33, vec![whole], true));
}

#[test]
fn a_frame_without_a_change_is_none() {
    let mut feed = Feed::new();
    let _watching = Taker::new();
    let before = moment();
    feed.frame(Changed::new(), Region::empty(), false, 5);
    assert_eq!((feed.frame, moment()), (0, before));
    feed.pointer(&Shape::Arrow.into(), (1, 2), 5);
    let pointed = moment();
    assert_ne!(pointed, before);
    feed.pointer(&Shape::Arrow.into(), (1, 2), 6);
    assert_eq!((feed.pointer_at, moment()), (5, pointed));
}

#[test]
fn nothing_is_remembered_for_nobody() {
    let mut feed = Feed::new();
    feed.frame(changed(&[(0, 0, 1, 1)]), Region::empty(), false, 5);
    assert!(feed.history.is_empty());
    let watching = Taker::new();
    feed.frame(changed(&[(0, 0, 1, 1)]), Region::empty(), false, 6);
    assert_eq!(feed.history.len(), 1);
    drop(watching);
    feed.frame(changed(&[(0, 0, 1, 1)]), Region::empty(), false, 7);
    assert!(feed.history.is_empty());
}

#[test]
fn four_may_watch_at_once() {
    let mut all: Vec<Option<Taker>> = (0..5).map(|_| Taker::new()).collect();
    assert_eq!(all.iter().map(Option::is_some).collect::<Vec<_>>(), [true, true, true, true, false]);
    all.pop();
    all.pop();
    assert!(Taker::new().is_some());
    drop(all);
    assert!(!watched());
}

#[test]
fn what_is_left_out_is_black_from_its_first_frame_and_back_after() {
    let mut feed = Feed::new();
    let mut d = taken(&feed);
    let mut picture = vec![0; 8 * 4 * 4];
    look(&mut d, &feed, true, &mut picture);
    feed.frame(Changed::new(), Region::from_rect(Rect::new(1, 0, 3, 1)), false, 5);
    let hidden = frame(look(&mut d, &feed, true, &mut picture));
    assert_eq!((hidden.masked, hidden.dirty), (true, vec![Rect::new(1, 0, 3, 1)]));
    assert_eq!(picture[..16], [1, 0, 0, 0xFF, 0, 0, 0, 0xFF, 0, 0, 0, 0xFF, 4, 0, 0, 0xFF]);
    feed.frame(Changed::new(), Region::empty(), false, 6);
    let back = frame(look(&mut d, &feed, true, &mut picture));
    assert_eq!((back.masked, back.dirty), (false, vec![Rect::new(1, 0, 3, 1)]));
    assert_eq!(picture[4..8], [2, 0, 0, 0xFF]);
}

#[test]
fn another_screen_loses_it_for_good() {
    let mut picture = vec![0; 8 * 4 * 4];
    let mut feed = Feed::new();
    let mut d = taken(&feed);
    // The secure screen comes and goes; the desktop after it is another.
    feed.frame(Changed::new(), Region::empty(), true, 5);
    assert!(matches!(look(&mut d, &feed, true, &mut picture), Look::Lost));
    feed.frame(Changed::new(), Region::empty(), false, 6);
    assert!(matches!(look(&mut d, &feed, true, &mut picture), Look::Lost));
    let mut d = taken(&feed);
    feed.restart();
    assert!(matches!(look(&mut d, &feed, true, &mut picture), Look::Lost));
    assert!(picture.iter().all(|&b| b == 0), "nothing of it was given");
}

#[test]
fn a_window_over_a_masked_one_is_not_masked() {
    let mut masks = Masks::default();
    let (back, front) = (Rect::new(0, 0, 10, 10), Rect::new(5, 0, 15, 10));
    masks.window(&[back], Some(Rect::new(1, 1, 9, 9)), true);
    masks.window(&[front], None, true);
    assert_eq!(masks.region().rects, [Rect::new(1, 1, 5, 9)]);
    // One that shows what is behind it shows it black.
    let mut masks = Masks::default();
    masks.window(&[back], Some(Rect::new(1, 1, 9, 9)), true);
    masks.window(&[front], None, false);
    assert_eq!(masks.region().rects, [Rect::new(1, 1, 9, 9)]);
}

#[test]
fn a_pointers_image_as_dxgi_gives_it() {
    assert_eq!(PointerShape::of(&Shape::Hidden.into()), None);
    // The system's arrow: a colour pointer, see-through around it.
    let arrow = PointerShape::of(&Shape::Arrow.into()).unwrap();
    assert_eq!((arrow.kind, arrow.pixels.len()), (PointerShape::COLOR, (arrow.width * arrow.height * 4) as usize));
    let alphas: Vec<u8> = arrow.pixels.iter().skip(3).step_by(4).copied().collect();
    assert!(alphas.contains(&0) && alphas.contains(&0xFF));
    // One that inverts the screen: masked colour, its top bytes a mask.
    let image = PointerImage { width: 3, height: 1, hot: (2, 0), pixels: vec![0x00FF_FFFF, 0xFF01_0203, 0] };
    let inverts = PointerShape::of(&Pointer { shape: Shape::Arrow, image: Some(std::sync::Arc::new(image)), drag: None }).unwrap();
    assert_eq!((inverts.kind, inverts.hot), (PointerShape::MASKED_COLOR, (2, 0)));
    assert_eq!(inverts.pixels, [0xFF, 0xFF, 0xFF, 0xFF, 3, 2, 1, 0, 0, 0, 0, 0xFF]);
}

/// A program of the headless runner with a 20 x 10 window at (30, 40).
fn runner() -> ApiContext {
    hold_clocks();
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.screen = (100, 80);
    let window = GuestWindow { hwnd: 0x50, style: VISIBLE_POPUP, visible: true, x: 30, y: 40, width: 20, height: 10, ..Default::default() };
    shared.gui.windows.push(window);
    let mut surface = Surface::new(20, 10, 32);
    surface.pixels.fill(0x0011_2233);
    shared.gdi.surfaces.insert(0x50, surface);
    drop(shared);
    ctx
}

fn blue_at(picture: &[u8], x: usize, y: usize) -> u8 {
    picture[(y * 100 + x) * 4]
}

#[test]
fn the_runner_composes_the_programs_windows_once_a_blank_when_they_changed() {
    let ctx = runner();
    let mut d = Duplicate::new(&ctx).unwrap();
    assert_eq!(d.size(), (100, 80));
    let mut picture = vec![0; 100 * 80 * 4];
    let first = frame(d.look(&ctx, &mut picture));
    assert_eq!((first.frames, first.dirty), (1, vec![Rect::new(0, 0, 100, 80)]));
    assert_eq!((blue_at(&picture, 30, 40), blue_at(&picture, 49, 49)), (0x33, 0x33));
    pass(100);
    assert!(matches!(d.look(&ctx, &mut picture), Look::Nothing));
    assert_eq!(due_in(&ctx), None, "nothing is due while nothing is drawn");
    // Drawn: the program is told so at once, and sees it.
    let before = moment();
    let draw = |x: usize, value: u32| {
        let mut shared = ctx.shared.borrow_mut();
        shared.gdi.surfaces.get_mut(&0x50).unwrap().pixels[x] = value;
        shared.gui.mark_layer_dirty();
    };
    draw(3, 0x0000_0055);
    assert_ne!(moment(), before);
    let drawn = frame(d.look(&ctx, &mut picture));
    assert_eq!((drawn.frames, drawn.dirty), (1, vec![Rect::new(33, 40, 34, 41)]));
    assert_eq!(blue_at(&picture, 33, 40), 0x55);
    // Drawn again before the next blank: it shows then, not before.
    draw(4, 0x0000_0066);
    assert!(matches!(d.look(&ctx, &mut picture), Look::Nothing));
    let due = due_in(&ctx).unwrap();
    assert!((1..=16).contains(&due), "{due}");
    pass(due.into());
    assert_eq!(frame(d.look(&ctx, &mut picture)).dirty, [Rect::new(34, 40, 35, 41)]);
    // Another screen size: lost.
    ctx.shared.borrow_mut().gui.screen = (64, 48);
    assert!(d.lost(&ctx));
}

#[test]
fn the_runner_shows_a_window_with_an_affinity_black() {
    let ctx = runner();
    let mut d = Duplicate::new(&ctx).unwrap();
    let mut picture = vec![0; 100 * 80 * 4];
    d.look(&ctx, &mut picture);
    pass(20);
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows[0].display_affinity = 0x11;
    shared.gui.mark_layer_dirty();
    drop(shared);
    let hidden = frame(d.look(&ctx, &mut picture));
    assert!(hidden.masked);
    assert_eq!((blue_at(&picture, 30, 40), blue_at(&picture, 49, 49)), (0, 0));
}

::std::thread_local! {
    static HOSTED: RefCell<Feed> = const { RefCell::new(Feed::new()) };
}

#[test]
fn a_host_gives_its_screen_and_what_the_program_draws_wakes_nobody() {
    set_host(|f| HOSTED.with(|feed| f(Screen { feed: &feed.borrow(), width: 8, height: 4, bgr: true, pixels: &pixels() })));
    let ctx = ApiContext::default();
    let mut d = Duplicate::new(&ctx).unwrap();
    let mut picture = vec![0; 8 * 4 * 4];
    assert_eq!(frame(d.look(&ctx, &mut picture)).frames, 1);
    // (Its desktop composes that first, and says so.)
    let before = moment();
    drew();
    assert_eq!(moment(), before);
    HOSTED.with(|feed| feed.borrow_mut().frame(changed(&[(0, 0, 1, 1)]), Region::empty(), false, 9));
    assert_ne!(moment(), before);
    assert_eq!(frame(d.look(&ctx, &mut picture)).dirty, [Rect::new(0, 0, 1, 1)]);
}

#[test]
fn a_wait_for_a_frame_ends_with_a_change_or_its_time() {
    hold_clocks();
    let (ctx, mut worker) = (ApiContext::default(), Worker::new(8));
    let seen = moment();
    let nap =|ctx: &ApiContext, worker: &mut Worker, ms: u32| {
        let (answer, took) = until_it_ends(ctx, worker, &mut |worker| nap_for_screen(ctx, worker, seen, ms) as u64);
        (answer == Nap::Woken as u64, took)
    };
    let (woken, took) = nap(&ctx, &mut worker, 50);
    assert!(!woken && (50..=52).contains(&took), "{took} ms");
    // Something changes while its thread is off the CPU.
    assert_eq!(nap_for_screen(&ctx, &mut worker, seen, 5000), Nap::OffCpu);
    stir();
    back_on_the_cpu(&ctx, &mut worker);
    assert_eq!(nap_for_screen(&ctx, &mut worker, seen, 5000), Nap::Woken);
    // And before the wait began: it does not sleep over it.
    assert_eq!(nap(&ctx, &mut worker, 5000), (true, 0));
}
