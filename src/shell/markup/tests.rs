//! Tests of the marks, the document and the markup window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WHITE: Rgb = 0xFFFFFF;

fn plain(w: i32, h: i32, colour: Rgb) -> Surface {
    let mut s = Surface::new(w, h, 32);
    s.pixels.fill(colour);
    s
}

/// Each pixel a colour of its own.
fn varied(w: i32, h: i32) -> Surface {
    let mut s = Surface::new(w, h, 32);
    for y in 0..h {
        for x in 0..w {
            s.pixels[(y * w + x) as usize] = ((x * 7 & 0xFF) as u32) << 16 | ((y * 5 & 0xFF) as u32) << 8 | ((x + y) & 0xFF) as u32;
        }
    }
    s
}

fn at(s: &Surface, x: i32, y: i32) -> Rgb {
    s.pixels[(y * s.width + x) as usize]
}

fn mods(shift: bool, ctrl: bool, alt: bool) -> Mods {
    Mods { shift, ctrl, alt, ..Mods::default() }
}

fn none() -> Mods {
    Mods::default()
}

/// An editor over a 400x300 picture on a 1024x768 screen: shown at
/// its own size (the canvas is larger).
fn editor(picture: Surface) -> Editor {
    Editor::new(picture, "C:\\Pictures\\Screenshots\\Screenshot 2026-12-17 101530.png", Prefs::default(), (1024, 768), 28, Scale::NORMAL)
}

fn centre(r: Rect) -> (i32, i32) {
    (r.left + r.width() / 2, r.top + r.height() / 2)
}

fn item(e: &Editor, part: Part) -> Item<Part> {
    e.items().into_iter().find(|i| i.id == part).unwrap_or_else(|| panic!("{part:?} is there"))
}

fn click(e: &mut Editor, part: Part) -> Outcome {
    let (x, y) = centre(item(e, part).rect);
    e.pointer_move(x, y);
    let o = e.pointer_down(x, y, true);
    e.pointer_up(x, y);
    o
}

/// A drag on the screen from the picture's pixel `a` to `b`.
fn drag(e: &mut Editor, a: Point, b: Point) {
    let (x0, y0) = e.to_screen(a);
    let (x1, y1) = e.to_screen(b);
    e.pointer_down(x0, y0, true);
    e.pointer_move((x0 + x1) / 2, (y0 + y1) / 2);
    e.pointer_move(x1, y1);
    e.pointer_up(x1, y1);
}

#[test]
fn prefs_are_kept_as_text_and_read_back() {
    let mut prefs = Prefs::default();
    assert_eq!(prefs.to_text(), "tool=pen;pen=0/4;highlighter=1/16;arrow=0/4;rectangle=0/4;oval=0/4;text=0/20;blur=pixelate");
    // What an older OTW kept (no oval, no text) reads with their defaults.
    assert_eq!(Prefs::parse("tool=pen;pen=0/4;highlighter=1/16;arrow=0/4;rectangle=0/4;blur=pixelate"), prefs);
    // A text's size is one of its own, not a line's width.
    assert_eq!(Prefs::parse("text=2/40").styles[5], Style { colour: 2, width: 40 });
    assert_eq!(Prefs::parse("text=2/4").styles[5], Prefs::default().styles[5]);
    assert_eq!(Prefs::parse("tool=eraser").tool, Tool::Eraser);
    prefs.tool = Tool::Arrow;
    prefs.styles[2] = Style { colour: 3, width: 8 };
    prefs.solid = true;
    assert_eq!(Prefs::parse(&prefs.to_text()), prefs);
    // Crop is never the tool a window opens with; what is not offered
    // is the default.
    assert_eq!(Prefs::parse("tool=crop;pen=9/4;arrow=1/7").tool, Tool::Pen);
    assert_eq!(Prefs::parse("tool=crop;pen=9/4;arrow=1/7"), Prefs::default());
}

#[test]
fn the_pen_draws_a_continuous_round_line_its_width_at_the_users_scale() {
    // Two points far apart: no gaps between them.
    let mut image = plain(100, 40, WHITE);
    Mark::Stroke { points: vec![(10, 20), (90, 20)], colour: 0xFF0000, width: 4, highlight: false }.apply(&mut image);
    for x in 10..=90 {
        assert_eq!(at(&image, x, 20), 0xFF0000, "covered at {x}");
        assert_eq!(at(&image, x, 19), 0xFF0000);
    }
    assert_eq!(at(&image, 50, 25), WHITE, "4 wide, no more");
    assert_eq!(at(&image, 50, 15), WHITE);
    // Round ends: the corner of the square end is not drawn.
    assert_eq!(at(&image, 7, 17), WHITE);
    // A click is a dot.
    let mut image = plain(20, 20, WHITE);
    Mark::Stroke { points: vec![(10, 10)], colour: 0, width: 4, highlight: false }.apply(&mut image);
    assert_eq!(at(&image, 10, 10), 0);
    assert_eq!(at(&image, 15, 10), WHITE);
    // Smoothed through the middles: a corner is rounded, the ends kept.
    let path = smooth(&[(0, 0), (20, 0), (20, 20)]);
    assert_eq!((path[0], *path.last().unwrap()), ((0.5, 0.5), (20.5, 20.5)));
    assert!(path.iter().all(|&(x, y)| !(x > 19.0 && y < 2.0)), "the corner is cut: {path:?}");
    // The editor draws with the width at the user's scale.
    let mut e = Editor::new(plain(200, 100, WHITE), "x.png", Prefs::default(), (1024, 768), 28, Scale(200));
    drag(&mut e, (20, 50), (180, 50));
    let Some(Mark::Stroke { width, .. }) = e.doc.last() else { panic!("a line") };
    assert_eq!(*width, 8, "4 px at 200 %");
}

#[test]
fn the_highlighter_multiplies_so_text_stays_dark_and_a_stroke_over_itself_does_not_darken() {
    let mut image = plain(60, 20, WHITE);
    // Black "text" and a grey.
    image.pixels[(10 * 60 + 20) as usize] = 0x000000;
    image.pixels[(10 * 60 + 30) as usize] = 0x808080;
    let yellow = COLOURS[1].0;
    // Over itself: there and back.
    Mark::Stroke { points: vec![(5, 10), (50, 10), (5, 10)], colour: yellow, width: 8, highlight: true }.apply(&mut image);
    assert_eq!(at(&image, 10, 10), yellow, "white paper turns yellow, once");
    assert_eq!(at(&image, 20, 10), 0x000000, "black text stays black");
    assert_eq!(at(&image, 30, 10), multiply_rgb(0x808080, yellow));
    assert_eq!(multiply_rgb(0x808080, WHITE), 0x808080);
}

#[test]
fn an_arrow_has_its_line_and_a_head_at_its_end() {
    let mut image = plain(120, 60, WHITE);
    Mark::Arrow { from: (10, 30), to: (110, 30), colour: 0x0000FF, width: 4 }.apply(&mut image);
    assert_eq!(at(&image, 30, 30), 0x0000FF, "the line");
    assert_eq!(at(&image, 30, 37), WHITE, "only the line there");
    // The head: wider than the line near its end, pointed at it.
    let head_rows = (0..60).filter(|&y| at(&image, 100, y) == 0x0000FF).count();
    assert!(head_rows >= 10, "the head is wide: {head_rows}");
    assert_eq!(at(&image, 108, 30), 0x0000FF, "up to its tip");
    assert_eq!(at(&image, 113, 30), WHITE, "nothing past it");
    // At 45° with Shift; along an axis when nearly so.
    assert_eq!(constrain_line((0, 0), (40, 37)), (38, 38));
    assert_eq!(constrain_line((0, 0), (40, 5)), (40, 0));
    assert_eq!(constrain_line((0, 0), (-3, -40)), (0, -40));
}

#[test]
fn a_rectangle_is_an_outline_inside_its_box() {
    let mut image = plain(50, 50, WHITE);
    Mark::Rectangle { rect: Rect::new(10, 10, 40, 30), colour: 0x00FF00, width: 3 }.apply(&mut image);
    assert_eq!(at(&image, 10, 10), 0x00FF00);
    assert_eq!(at(&image, 12, 20), 0x00FF00);
    assert_eq!(at(&image, 13, 20), WHITE, "3 wide");
    assert_eq!(at(&image, 39, 29), 0x00FF00);
    assert_eq!(at(&image, 40, 30), WHITE, "inside its box");
    assert_eq!(at(&image, 25, 20), WHITE, "not filled");
    // Shift: a square.
    assert_eq!(box_of((10, 10), (30, 15), true), Rect::new(10, 10, 31, 31));
    assert_eq!(box_of((30, 30), (10, 25), true), Rect::new(10, 10, 31, 31));
}

#[test]
fn blur_destroys_what_was_under_it_in_large_coarse_blocks_or_blacks_it_out() {
    let mut a = varied(64, 64);
    let rect = Rect::new(8, 8, 40, 24);
    Mark::Blur { rect, solid: false, block: 16 }.apply(&mut a);
    // Every block is one colour, every channel a multiple of 32.
    for (bx, by) in [(8, 8), (24, 8)] {
        let c = at(&a, bx, by);
        for y in by..by + 16 {
            for x in bx..bx + 16 {
                assert_eq!(at(&a, x, y), c);
            }
        }
        for shift in [0, 8, 16] {
            let v = c >> shift & 0xFF;
            assert!(v % 32 == 0 || v == 255, "{c:06x}");
        }
    }
    // Outside it, nothing changed.
    assert_eq!(at(&a, 7, 8), at(&varied(64, 64), 7, 8));
    assert_eq!(at(&a, 40, 8), at(&varied(64, 64), 40, 8));
    // The pixels moved about inside a block: the same picture comes
    // out, so nothing of their order (the text) is left.
    let mut b = varied(64, 64);
    for y in 8..24 {
        let row = (y * 64) as usize;
        b.pixels[row + 8..row + 24].reverse();
        b.pixels[row + 24..row + 40].reverse();
    }
    let mut swapped = b.clone();
    for y in 0..8 {
        let (top, bottom) = ((8 + y) * 64, (23 - y) * 64);
        for x in 8..40 {
            swapped.pixels.swap((top + x) as usize, (bottom + x) as usize);
        }
    }
    Mark::Blur { rect, solid: false, block: 16 }.apply(&mut swapped);
    assert_eq!(swapped.pixels[(8 * 64) as usize..(24 * 64) as usize], a.pixels[(8 * 64) as usize..(24 * 64) as usize]);
    // Black box: black.
    let mut c = varied(64, 64);
    Mark::Blur { rect, solid: true, block: 16 }.apply(&mut c);
    assert!((8..24).all(|y| (8..40).all(|x| at(&c, x, y) == 0)));
    // The editor's blocks are 16 px at the user's scale at least, and
    // larger for a large area.
    let e = editor(varied(400, 300));
    assert_eq!(e.block(Rect::sized(0, 0, 100, 20)), 16);
    assert_eq!(e.block(Rect::sized(0, 0, 200, 120)), 30);
    let e = Editor::new(varied(400, 300), "x.png", Prefs::default(), (2048, 1536), 56, Scale(200));
    assert_eq!(e.block(Rect::sized(0, 0, 100, 20)), 32);
}

#[test]
fn crop_has_handles_and_is_applied_and_undone_as_one_change() {
    let mut e = editor(varied(400, 300));
    let original = e.doc.picture().clone();
    assert_eq!(click(&mut e, Part::Tool(Tool::Crop)), Outcome::Redraw);
    assert_eq!(e.crop, Some(Rect::new(0, 0, 400, 300)), "the whole picture, its handles at the edges");
    // The top-left handle dragged in, the bottom-right one too.
    let (x, y) = e.to_screen((0, 0));
    assert_eq!(e.cursor(x, y), Shape::SizeNwse);
    e.pointer_down(x, y, true);
    let (x1, y1) = e.to_screen((50, 40));
    e.pointer_up(x1, y1);
    assert_eq!(e.crop, Some(Rect::new(50, 40, 400, 300)));
    let (x, y) = e.to_screen((399, 299));
    e.pointer_down(x, y, true);
    let (x1, y1) = e.to_screen((249, 199));
    e.pointer_up(x1, y1);
    assert_eq!(e.crop, Some(Rect::new(50, 40, 250, 200)));
    // Dragged by its inside, it moves.
    let (x, y) = e.to_screen((150, 120));
    assert_eq!(e.cursor(x, y), Shape::SizeAll);
    e.pointer_down(x, y, true);
    let (x1, y1) = e.to_screen((160, 125));
    e.pointer_up(x1, y1);
    assert_eq!(e.crop, Some(Rect::new(60, 45, 260, 205)));
    // Not applied yet: the picture is whole, the rest shown dimmed.
    assert_eq!(e.doc.picture().width, 400);
    assert!(!e.doc.dirty());
    assert_eq!(click(&mut e, Part::ApplyCrop), Outcome::Redraw);
    assert_eq!((e.doc.picture().width, e.doc.picture().height), (200, 160));
    assert_eq!(at(e.doc.picture(), 0, 0), at(&original, 60, 45));
    assert_eq!(e.tool(), Tool::Pen, "back to the tool before");
    assert!(e.doc.dirty());
    e.undo();
    assert_eq!(e.doc.picture().pixels, original.pixels);
    e.redo();
    assert_eq!(e.doc.picture().width, 200);
    // From the keyboard: Shift+arrows size from the bottom right,
    // Alt+arrows from the top left, the arrows move it, Enter applies.
    let mut e = editor(varied(400, 300));
    e.key(Key::Char('c'), none());
    e.key(Key::Left, mods(true, true, false));
    e.key(Key::Up, mods(true, false, false));
    e.key(Key::Right, mods(false, true, true));
    assert_eq!(e.crop, Some(Rect::new(10, 0, 390, 299)));
    e.key(Key::Left, none());
    assert_eq!(e.crop, Some(Rect::new(9, 0, 389, 299)));
    // Esc puts it back, then leaves Crop.
    e.key(Key::Escape, none());
    assert_eq!(e.crop, Some(Rect::new(0, 0, 400, 300)));
    e.key(Key::Escape, none());
    assert_eq!((e.crop, e.tool()), (None, Tool::Pen));
    e.key(Key::Char('c'), none());
    e.key(Key::Left, mods(true, false, false));
    assert_eq!(e.key(Key::Enter, none()), Outcome::Redraw);
    assert_eq!(e.doc.picture().width, 399);
    // Another tool applies a crop chosen.
    e.key(Key::Char('c'), none());
    e.key(Key::Up, mods(true, false, false));
    e.key(Key::Char('a'), none());
    assert_eq!((e.doc.picture().height, e.tool()), (299, Tool::Arrow));
}

#[test]
fn a_shape_just_drawn_keeps_its_handles_and_the_mouse_and_keys_adjust_it_as_one_change() {
    let mut e = editor(plain(400, 300, WHITE));
    e.key(Key::Char('a'), none());
    drag(&mut e, (50, 50), (150, 100));
    assert_eq!(e.doc.last(), Some(&Mark::Arrow { from: (50, 50), to: (150, 100), colour: COLOURS[0].0, width: 4 }));
    assert!(e.selected && e.doc.dirty());
    // In the picture at once (what is copied is what is shown).
    assert_ne!(at(e.doc.picture(), 100, 75), WHITE);
    // Its end dragged.
    let (x, y) = e.to_screen((150, 100));
    assert_eq!(e.cursor(x, y), Shape::Cross);
    e.pointer_down(x, y, true);
    let (x1, y1) = e.to_screen((200, 120));
    e.pointer_up(x1, y1);
    assert_eq!(e.adjustable(), Some(Geometry::Line((50, 50), (200, 120))));
    // The keys move it, Shift its end, Alt its start.
    e.key(Key::Right, none());
    e.key(Key::Down, mods(false, true, false));
    assert_eq!(e.adjustable(), Some(Geometry::Line((51, 60), (201, 130))));
    e.key(Key::Left, mods(true, false, false));
    e.key(Key::Up, mods(false, false, true));
    assert_eq!(e.adjustable(), Some(Geometry::Line((51, 59), (200, 130))));
    // A colour and a width picked change it.
    e.key(Key::Char('4'), none());
    e.key(Key::Char(']'), none());
    assert_eq!(e.doc.last(), Some(&Mark::Arrow { from: (51, 59), to: (200, 130), colour: COLOURS[3].0, width: 8 }));
    // One change, undone at once.
    assert_eq!(e.doc.marks().count(), 1);
    e.undo();
    assert_eq!(e.doc.picture().pixels, plain(400, 300, WHITE).pixels);
    assert!(!e.doc.dirty());
    // A click (no drag) draws nothing.
    let mut e = editor(plain(400, 300, WHITE));
    e.key(Key::Char('r'), none());
    let (x, y) = e.to_screen((10, 10));
    e.pointer_down(x, y, true);
    e.pointer_up(x + 1, y);
    assert_eq!(e.doc.marks().count(), 0);
    // Shift draws a square; drawing another lets the first go.
    e.set_mods(mods(true, false, false));
    drag(&mut e, (10, 10), (60, 30));
    e.set_mods(none());
    assert_eq!(e.adjustable(), Some(Geometry::Box(Rect::new(10, 10, 61, 61))));
    drag(&mut e, (200, 200), (250, 250));
    assert_eq!(e.doc.marks().count(), 2);
    // Delete removes the one just drawn (and Ctrl+Y brings it back).
    e.key(Key::Delete, none());
    assert_eq!(e.doc.marks().count(), 1);
    e.key(Key::Char('y'), mods(false, true, false));
    assert_eq!(e.doc.marks().count(), 2);
}

#[test]
fn the_keyboard_alone_draws_with_the_pen_and_makes_and_keeps_shapes() {
    let mut e = editor(plain(400, 300, WHITE));
    assert_eq!(e.tool(), Tool::Pen);
    // The arrows move the pen (lifted) from the middle.
    e.key(Key::Right, mods(false, true, false));
    assert_eq!((e.pen, e.pen_down), (Some((210, 150)), false));
    // Enter puts it down, the arrows draw, Enter lifts it.
    e.key(Key::Enter, none());
    for _ in 0..3 {
        e.key(Key::Right, mods(false, true, false));
    }
    e.key(Key::Down, mods(false, true, false));
    assert_eq!(e.doc.marks().count(), 0, "drawing, not yet in");
    e.key(Key::Enter, none());
    assert_eq!(e.doc.last(), Some(&Mark::Stroke { points: vec![(210, 150), (220, 150), (230, 150), (240, 150), (240, 160)], colour: COLOURS[0].0, width: 4, highlight: false }));
    assert_eq!(at(e.doc.picture(), 225, 150), COLOURS[0].0);
    // Esc while drawing lets the line go.
    e.key(Key::Enter, none());
    e.key(Key::Left, none());
    e.key(Key::Escape, none());
    assert_eq!((e.doc.marks().count(), e.pen_down), (1, false));
    // A rectangle: the first arrow makes one in the middle, the keys
    // move and size it, Enter keeps it, the next arrow makes another.
    e.key(Key::Char('r'), none());
    e.key(Key::Down, none());
    assert_eq!(e.adjustable(), Some(Geometry::Box(Rect::new(100, 75, 300, 225))));
    e.key(Key::Down, none());
    e.key(Key::Right, mods(true, false, false));
    assert_eq!(e.adjustable(), Some(Geometry::Box(Rect::new(100, 76, 301, 226))));
    e.key(Key::Enter, none());
    assert_eq!(e.adjustable(), None);
    e.key(Key::Up, none());
    assert_eq!(e.doc.marks().count(), 3);
    // Blur from the keyboard; B again: a black box.
    e.key(Key::Enter, none());
    e.key(Key::Char('b'), none());
    e.key(Key::Enter, none());
    e.key(Key::Char('b'), none());
    assert!(matches!(e.doc.last(), Some(Mark::Blur { solid: true, .. })));
    assert_eq!(at(e.doc.picture(), 150, 100), 0);
}

#[test]
fn undo_and_redo_take_back_every_change_and_saving_is_remembered() {
    let mut e = editor(varied(200, 100));
    let original = e.doc.picture().clone();
    drag(&mut e, (10, 10), (100, 50));
    e.key(Key::Char('h'), none());
    drag(&mut e, (10, 80), (150, 80));
    e.key(Key::Char('b'), none());
    drag(&mut e, (120, 10), (190, 40));
    e.key(Key::Char('c'), none());
    e.key(Key::Left, mods(true, true, false));
    e.key(Key::Enter, none());
    assert_eq!(e.doc.marks().map(Mark::name).collect::<Vec<_>>(), ["pen line", "highlight", "blur", "crop"]);
    let done = e.doc.picture().clone();
    for _ in 0..4 {
        e.key(Key::Char('z'), mods(false, true, false));
    }
    assert_eq!(e.doc.picture().pixels, original.pixels, "every change undone, the blur too");
    assert_eq!(e.message.as_deref(), Some("Undone: pen line."));
    assert_eq!(e.key(Key::Char('z'), mods(false, true, false)), Outcome::Redraw);
    assert_eq!(e.message.as_deref(), Some("Nothing to undo."));
    for _ in 0..3 {
        e.key(Key::Char('y'), mods(false, true, false));
    }
    e.key(Key::Char('z'), mods(true, true, false));
    assert_eq!(e.doc.picture().pixels, done.pixels, "Ctrl+Y and Ctrl+Shift+Z redo");
    // Saved, then a change, then undone back to the save: unchanged.
    e.saved(None);
    assert!(!e.doc.dirty() && e.title() == "Screenshot 2026-12-17 101530.png - Markup");
    e.undo();
    assert!(e.doc.dirty() && e.title().starts_with('*'));
    e.redo();
    assert!(!e.doc.dirty());
    // A new change after an undo: redo has nothing.
    e.undo();
    e.key(Key::Char('p'), none());
    drag(&mut e, (1, 1), (5, 5));
    assert!(!e.doc.can_redo());
}

#[test]
fn copy_save_and_save_as_take_what_is_being_drawn_and_closing_with_changes_asks() {
    let mut e = editor(plain(200, 100, WHITE));
    assert_eq!(e.key(Key::Escape, none()), Outcome::Close, "nothing changed: closes at once");
    // A line being drawn from the keyboard, a crop chosen: Copy takes
    // them.
    e.key(Key::Enter, none());
    e.key(Key::Right, mods(false, true, false));
    assert_eq!(e.key(Key::Char('c'), mods(false, true, false)), Outcome::Copy);
    assert_eq!(e.doc.marks().count(), 1);
    assert_eq!(e.finished().width, 200);
    assert_eq!(e.key(Key::Char('s'), mods(false, true, false)), Outcome::Save);
    assert_eq!(e.key(Key::Char('S'), mods(true, true, false)), Outcome::SaveAs);
    assert_eq!(click(&mut e, Part::Copy), Outcome::Copy);
    assert_eq!(e.hint(), "Copied to the clipboard.");
    // Esc with changes: asked; Esc goes back, N closes, S saves then
    // closes.
    assert_eq!(e.key(Key::Escape, none()), Outcome::Redraw);
    assert!(e.asking);
    assert_eq!(e.spoken(), "Save the changes to Screenshot 2026-12-17 101530.png? Save, button, shortcut S. S saves, N closes without saving, Escape goes back.");
    assert_eq!(e.key(Key::Escape, none()), Outcome::Redraw);
    assert!(!e.asking);
    e.request_close();
    assert_eq!(e.key(Key::Char('n'), none()), Outcome::Close);
    e.request_close();
    assert_eq!(e.key(Key::Enter, none()), Outcome::Save);
    assert!(e.closing);
    // By the mouse: the ×, then Don't save.
    let mut e = editor(plain(200, 100, WHITE));
    drag(&mut e, (10, 10), (50, 50));
    assert_eq!(click(&mut e, Part::Close), Outcome::Redraw);
    assert_eq!(click(&mut e, Part::Ask(Answer::Discard)), Outcome::Close);
}

#[test]
fn the_picture_fits_the_window_never_larger_and_the_pointer_maps_to_its_pixels() {
    // Small: at its own size.
    let e = editor(plain(400, 300, WHITE));
    assert_eq!((e.view().width(), e.view().height(), e.zoom()), (400, 300, 100));
    assert_eq!(e.to_picture(e.view().left + 10, e.view().top + 20), (10, 20));
    // Large: fitted, its shape kept; the pointer maps back.
    let e = editor(plain(2000, 1000, WHITE));
    let v = e.view();
    assert!(v.width() <= e.canvas().width() && (v.width() * 1000 - v.height() * 2000).abs() <= 2000, "{v:?}");
    assert!(e.zoom() < 100);
    let (x, y) = e.to_screen((1000, 500));
    let back = e.to_picture(x, y);
    assert!((back.0 - 1000).abs() <= 3 && (back.1 - 500).abs() <= 3, "{back:?}");
    // At 200 % the window and its parts are twice as large; a drag of
    // a few pixels is still a click.
    let small = editor(plain(400, 300, WHITE));
    let big = Editor::new(plain(400, 300, WHITE), "x.png", Prefs::default(), (2048, 1536), 56, Scale(200));
    assert_eq!(item(&big, Part::Copy).rect.height(), 2 * item(&small, Part::Copy).rect.height());
    assert_eq!(big.rect.width(), 2 * small.rect.width());
    // Handles are found from as far at 200 % as at 100 % on the screen.
    let mut big = big;
    big.key(Key::Char('c'), none());
    let (x, y) = big.to_screen((0, 0));
    assert_eq!(big.cursor(x + 14, y + 14), Shape::SizeNwse);
}

#[test]
fn the_window_paints_the_picture_and_its_parts_and_a_narrow_window_drops_the_keys_from_the_labels() {
    let mut e = editor(plain(400, 300, 0x123456));
    e.key(Key::Char('a'), none());
    drag(&mut e, (20, 20), (200, 200));
    let mut target = Surface::new(1024, 768, 32);
    let clip = crate::win32::gfx::Region::from_rect(target.bounds());
    e.paint(&mut Painter { surface: &mut target, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, true);
    let v = e.view();
    assert_eq!(at(&target, v.left + 300, v.top + 280), 0x123456, "the picture, as it is");
    assert_eq!(at(&target, v.left + 100, v.top + 100), COLOURS[0].0, "the arrow on it");
    // Handles at its ends.
    let (x, y) = e.to_screen((20, 20));
    assert_eq!(at(&target, x, y), theme::accent());
    // Wide enough here for the keys by the names; narrow, without.
    assert_eq!(e.tier(), 0);
    let narrow = Editor::new(plain(400, 300, 0), "x.png", Prefs::default(), (640, 480), 28, Scale::NORMAL);
    assert!(narrow.tier() > 0);
    let tiny = Editor::new(plain(400, 300, 0), "x.png", Prefs::default(), (800, 600), 28, Scale(200));
    assert_eq!(tiny.tier(), 2);
    for e in [&narrow, &tiny] {
        let items = e.items();
        for item in &items {
            assert!(item.rect.right <= e.rect.right && item.rect.left >= e.rect.left, "{:?} in the window", item.id);
        }
    }
}

#[test]
fn a_screen_reader_hears_the_parts_the_picture_the_tool_and_the_keys() {
    let mut e = editor(plain(400, 300, WHITE));
    assert_eq!(
        e.spoken(),
        "Markup, Screenshot 2026-12-17 101530.png, 400 by 300 pixels. Pen, red, 4 pixels. Drag to draw, or press Enter to put the pen down and the arrow keys to draw. Tab for the toolbar, Escape closes."
    );
    e.key(Key::Char('a'), none());
    e.key(Key::Right, none());
    assert_eq!(
        e.spoken(),
        "Markup, Screenshot 2026-12-17 101530.png, 400 by 300 pixels, 1 change, not saved. Arrow, red, 4 pixels. Arrow from 100, 75 to 200, 150. The arrow keys move it, Shift and the arrow keys move its end, Alt and the arrow keys its start, Enter keeps it, Delete removes it. Tab for the toolbar, Escape closes."
    );
    // Tab goes through the parts, each said with its key.
    e.key(Key::Tab, none());
    assert_eq!(e.spoken(), "Crop, toggle button, Off, shortcut C");
    e.key(Key::Right, none());
    e.key(Key::Right, none());
    e.key(Key::Right, none());
    assert_eq!(e.spoken(), "Arrow, toggle button, On, shortcut A");
    e.key(Key::End, none());
    assert_eq!(e.spoken(), "Close, button, shortcut Escape");
    // Shift+Tab from the first part, Tab from the last: the picture.
    e.key(Key::Tab, none());
    assert_eq!(e.focus.id, None);
    // Enter on a part uses it.
    e.key(Key::Tab, none());
    e.key(Key::Char(' '), none());
    assert_eq!(e.tool(), Tool::Crop);
    // A part that cannot be used now says so.
    let e = editor(plain(10, 10, WHITE));
    assert_eq!(panel::describe(&item(&e, Part::Undo)), "Undo, button, shortcut Ctrl+Z, unavailable");
    assert_eq!(panel::describe(&item(&e, Part::Colour(1))), "Yellow, toggle button, Off, shortcut 2");
}

// ── Text, oval, eraser and zoom (#631) ───────────────────────────────

fn ctrl() -> Mods {
    mods(false, true, false)
}

/// Whether any pixel of `rect` of `s` is `colour`.
fn any_in(s: &Surface, rect: Rect, colour: Rgb) -> bool {
    let r = rect.intersect(&s.bounds());
    (r.top..r.bottom).any(|y| (r.left..r.right).any(|x| at(s, x, y) == colour))
}

#[test]
fn an_oval_is_a_smooth_outline_inside_its_box_and_shift_makes_a_circle() {
    let mut image = plain(100, 60, WHITE);
    Mark::Oval { rect: Rect::new(10, 10, 90, 50), colour: 0xFF0000, width: 4 }.apply(&mut image);
    // On the curve at its ends and its top and bottom.
    assert_eq!(at(&image, 11, 30), 0xFF0000);
    assert_eq!(at(&image, 88, 30), 0xFF0000);
    assert_eq!(at(&image, 50, 11), 0xFF0000);
    assert_eq!(at(&image, 50, 48), 0xFF0000);
    // Hollow, and the box's corners are not drawn.
    assert_eq!(at(&image, 50, 30), WHITE);
    assert_eq!(at(&image, 11, 11), WHITE);
    assert_eq!(at(&image, 88, 48), WHITE);
    // Outside its box: nothing.
    assert!(!any_in(&image, Rect::new(0, 0, 100, 10), 0xFF0000) && !any_in(&image, Rect::new(0, 50, 100, 60), 0xFF0000));
    // Its edge is antialiased: some pixels between red and white.
    assert!(image.pixels.iter().any(|&p| p != WHITE && p != 0xFF0000));
    // Wider than its half: filled.
    let mut image = plain(40, 40, WHITE);
    Mark::Oval { rect: Rect::new(10, 10, 30, 30), colour: 0, width: 16 }.apply(&mut image);
    assert_eq!(at(&image, 20, 20), 0);
    // The tool: O, a drag; Shift makes a circle; it stays adjustable.
    let mut e = editor(plain(400, 300, WHITE));
    assert_eq!(e.key(Key::Char('o'), none()), Outcome::Redraw);
    assert_eq!(e.tool(), Tool::Oval);
    e.set_mods(mods(true, false, false));
    drag(&mut e, (100, 100), (180, 140));
    let Some(Mark::Oval { rect, colour, width }) = e.doc.last().cloned() else { panic!("an oval") };
    assert_eq!((rect.width(), rect.height(), colour, width), (81, 81, COLOURS[0].0, 4));
    assert!(e.selected);
    // A colour picked changes it (one change still).
    e.set_mods(none());
    e.key(Key::Char('4'), none());
    assert!(matches!(e.doc.last(), Some(Mark::Oval { colour, .. }) if *colour == COLOURS[3].0));
    assert_eq!(e.doc.marks().count(), 1);
    // By the keys alone: an arrow makes one in the middle.
    let mut e = editor(plain(400, 300, WHITE));
    e.key(Key::Char('o'), none());
    e.key(Key::Right, none());
    assert_eq!(e.doc.last().map(Mark::geometry), Some(Some(Geometry::Box(Rect::new(100, 75, 300, 225)))));
    assert!(e.spoken().contains("Oval 200 by 150 pixels at 100, 75."), "{}", e.spoken());
}

#[test]
fn text_is_typed_where_clicked_put_in_with_enter_and_stays_movable() {
    let mut e = editor(plain(400, 300, WHITE));
    e.key(Key::Char('t'), none());
    assert_eq!(e.tool(), Tool::Text);
    let (x, y) = e.to_screen((50, 40));
    e.pointer_down(x, y, true);
    e.pointer_up(x, y);
    assert!(e.typing);
    // Tool letters, colour digits and [ ] are text now.
    for c in "Bug 1 [p]".chars() {
        assert_eq!(e.key(Key::Char(c), none()), Outcome::Redraw);
    }
    assert_eq!(e.tool(), Tool::Text);
    e.key(Key::Backspace, none());
    e.key(Key::Enter, mods(true, false, false));
    e.key(Key::Char('x'), none());
    assert!(e.spoken().contains("Typing at 50, 40: Bug 1 [p, new line, x."), "{}", e.spoken());
    assert!(e.hint().starts_with("Type"));
    // Nothing is in the picture until Enter.
    assert_eq!(e.doc.marks().count(), 0);
    assert_eq!(e.key(Key::Enter, none()), Outcome::Redraw);
    assert!(!e.typing && e.selected);
    let Some(Mark::Text { at: spot, text, colour, size }) = e.doc.last().cloned() else { panic!("a text") };
    assert_eq!((spot, text.as_str(), colour, size), ((50, 40), "Bug 1 [p\nx", COLOURS[0].0, 20));
    // It is drawn in its colour, in its box and nowhere else.
    let picture = e.doc.picture();
    let b = e.doc.last().unwrap().bounds();
    assert_eq!((b.left, b.top), (50, 40));
    assert_eq!(b.height(), 2 * crate::win32::user::face_height(20, false));
    assert!(any_in(picture, b, COLOURS[0].0));
    assert!(!any_in(picture, Rect::new(0, 0, 400, 39), COLOURS[0].0));
    // Selected: a colour and a size picked change it; the arrows move
    // it (Shift too: a text has no size to drag).
    e.key(Key::Char('5'), none());
    e.key(Key::Char(']'), none());
    assert!(matches!(e.doc.last(), Some(Mark::Text { colour, size: 32, .. }) if *colour == COLOURS[4].0));
    e.key(Key::Right, mods(true, false, false));
    e.key(Key::Down, none());
    assert!(matches!(e.doc.last(), Some(Mark::Text { at: (51, 41), .. })));
    assert_eq!(e.doc.marks().count(), 1, "one change");
    // Delete takes it out.
    e.key(Key::Delete, none());
    assert_eq!(e.doc.marks().count(), 0);
}

#[test]
fn text_by_the_keys_alone_and_esc_undo_and_an_empty_one_put_nothing_in() {
    let mut e = editor(plain(400, 300, WHITE));
    e.key(Key::Char('t'), none());
    // The spot starts at a quarter of the picture; the arrows move it.
    e.key(Key::Right, none());
    e.key(Key::Down, ctrl());
    assert_eq!(e.pen, Some((101, 85)));
    assert!(e.spoken().contains("Text goes at 101, 85."), "{}", e.spoken());
    e.key(Key::Enter, none());
    assert!(e.typing);
    e.key(Key::Char('o'), none());
    e.key(Key::Char('k'), none());
    e.key(Key::Enter, none());
    assert!(matches!(e.doc.last(), Some(Mark::Text { at: (101, 85), text, .. }) if text == "ok"));
    // Enter keeps it; Enter again starts another; Esc drops that one.
    e.key(Key::Enter, none());
    assert!(!e.selected);
    e.key(Key::Enter, none());
    e.key(Key::Char('z'), none());
    e.key(Key::Escape, none());
    assert!(!e.typing && e.doc.marks().count() == 1);
    // Ctrl+Z while typing drops the text first, then undoes.
    e.key(Key::Enter, none());
    e.key(Key::Char('z'), none());
    e.key(Key::Char('z'), ctrl());
    assert!(!e.typing && e.doc.marks().count() == 1);
    e.key(Key::Char('z'), ctrl());
    assert_eq!(e.doc.marks().count(), 0);
    // An empty text is not a change; another tool puts a typed one in.
    e.key(Key::Enter, none());
    e.key(Key::Enter, none());
    assert_eq!(e.doc.marks().count(), 0);
    e.key(Key::Enter, none());
    e.key(Key::Char('a'), none());
    e.pointer_down(item(&e, Part::Tool(Tool::Pen)).rect.left + 2, item(&e, Part::Tool(Tool::Pen)).rect.top + 2, true);
    assert_eq!(e.tool(), Tool::Pen);
    assert!(matches!(e.doc.last(), Some(Mark::Text { text, .. }) if text == "a"));
    // The prefs keep the text's colour and size.
    e.set_tool(Tool::Text);
    e.key(Key::Char('2'), none());
    e.key(Key::Char('['), none());
    assert_eq!(e.prefs.styles[5], Style { colour: 1, width: 16 });
    assert!(item(&e, Part::Thinner).name == "Smaller" && item(&e, Part::Thicker).name == "Larger");
}

#[test]
fn the_eraser_takes_out_a_whole_mark_and_undo_puts_it_back() {
    let mut e = editor(plain(400, 300, WHITE));
    // A red line and a blue rectangle.
    drag(&mut e, (20, 50), (200, 50));
    e.key(Key::Char('r'), none());
    e.key(Key::Char('4'), none());
    drag(&mut e, (100, 100), (300, 200));
    assert_eq!(at(e.doc.picture(), 100, 50), COLOURS[0].0);
    // E, a press on the line: gone, the rectangle stays.
    e.key(Key::Char('e'), none());
    assert_eq!(e.tool(), Tool::Eraser);
    let (x, y) = e.to_screen((100, 51));
    assert_eq!(e.cursor(x, y), Shape::Hand);
    e.pointer_down(x, y, true);
    e.pointer_up(x, y);
    assert_eq!(at(e.doc.picture(), 100, 50), WHITE);
    assert_eq!(at(e.doc.picture(), 100, 150), COLOURS[3].0);
    assert_eq!(e.message.as_deref(), Some("Erased: pen line."));
    // A press on nothing erases nothing.
    let (x, y) = e.to_screen((200, 150));
    e.pointer_down(x, y, true);
    e.pointer_up(x, y);
    assert_eq!(at(e.doc.picture(), 100, 150), COLOURS[3].0, "inside the outline is not on it");
    // Undo: back; redo: gone again.
    e.undo();
    assert_eq!(at(e.doc.picture(), 100, 50), COLOURS[0].0);
    assert_eq!(e.message.as_deref(), Some("Undone: erase."));
    e.redo();
    assert_eq!(at(e.doc.picture(), 100, 50), WHITE);
    // A drag over both takes each out.
    e.undo();
    drag(&mut e, (100, 52), (100, 100));
    assert_eq!(e.doc.shown(), Vec::new());
    assert_eq!(e.doc.picture().pixels, plain(400, 300, WHITE).pixels);
}

#[test]
fn the_eraser_by_the_keys_picks_marks_in_turn_and_finds_them_after_a_crop() {
    let mut e = editor(plain(400, 300, WHITE));
    drag(&mut e, (20, 50), (200, 50));
    e.key(Key::Char('a'), none());
    drag(&mut e, (300, 200), (350, 250));
    // Cropped: the line's mark is in the old picture's pixels.
    e.key(Key::Char('c'), none());
    e.crop = Some(Rect::new(10, 10, 390, 290));
    e.key(Key::Enter, none());
    assert_eq!(e.doc.picture().width, 380);
    e.key(Key::Char('e'), none());
    // The first arrow picks the last mark; on, round.
    e.key(Key::Right, none());
    let shown = e.doc.shown();
    assert_eq!(shown.len(), 2);
    assert_eq!(e.pick, Some(shown[1].0));
    assert!(e.spoken().contains("Picked: arrow at"), "{}", e.spoken());
    e.key(Key::Right, none());
    assert_eq!(e.pick, Some(shown[0].0));
    assert!(e.spoken().contains("Picked: pen line at 7, 37, 1 of 2."), "{}", e.spoken());
    // Its box is where it shows now.
    assert!(shown[0].1.contains(100, 40));
    // Enter takes it out; the pick goes on to what is left.
    e.key(Key::Enter, none());
    assert_eq!(at(e.doc.picture(), 90, 40), WHITE);
    assert_eq!(e.doc.shown().len(), 1);
    assert_eq!(e.pick, Some(shown[1].0));
    // And the mouse finds marks under a crop too.
    e.undo();
    let (x, y) = e.to_screen((90, 40));
    e.pointer_down(x, y, true);
    e.pointer_up(x, y);
    assert_eq!(at(e.doc.picture(), 90, 40), WHITE);
    // Esc lets go of the pick before closing.
    e.key(Key::Left, none());
    assert_eq!(e.key(Key::Escape, none()), Outcome::Redraw);
    assert_eq!(e.pick, None);
}

#[test]
fn ctrl_plus_minus_and_zero_zoom_and_fit_and_the_view_scrolls_to_what_the_keys_draw() {
    let mut e = editor(plain(2000, 1000, WHITE));
    let fit = e.zoom();
    assert!(fit < 50, "{fit}");
    assert_eq!(e.key(Key::Char('='), ctrl()), Outcome::Redraw);
    assert_eq!(e.zoom(), 50);
    e.key(Key::Char('+'), mods(true, true, false));
    e.key(Key::Char('+'), mods(true, true, false));
    assert_eq!(e.zoom(), 100);
    assert_eq!(e.message.as_deref(), Some("Zoom 100 %."));
    // Larger than the room: the view reaches past the canvas.
    assert!(e.view().width() > e.canvas().width());
    // The pointer still maps to the picture's pixels.
    let (x, y) = e.to_screen((1000, 500));
    assert_eq!(e.to_picture(x, y), (1000, 500));
    // The keyboard's pen at the far right is brought into sight.
    e.pen = Some((1990, 990));
    e.key(Key::Left, none());
    let (px, py) = e.to_screen((1989, 990));
    assert!(e.canvas().contains(px, py), "{px},{py} in {:?}", e.canvas());
    e.key(Key::Char('-'), ctrl());
    assert_eq!(e.zoom(), 67);
    e.key(Key::Char('0'), ctrl());
    assert_eq!((e.zoom, e.zoom()), (Zoom::Fit, fit));
    // The buttons say their keys.
    assert_eq!(panel::describe(&item(&e, Part::ZoomIn)), format!("Zoom in, button, {fit} %, shortcut Ctrl+plus"));
    assert_eq!(panel::describe(&item(&e, Part::Fit)), "Fit, toggle button, On, shortcut Ctrl+0");
    assert_eq!(click(&mut e, Part::ZoomIn), Outcome::Redraw);
    assert_eq!(e.zoom(), 50);
    click(&mut e, Part::Fit);
    assert_eq!(e.zoom, Zoom::Fit);
    // A small picture fits at 100 %, and zooms in past it on request.
    let mut e = editor(plain(40, 30, WHITE));
    e.key(Key::Char('='), ctrl());
    assert_eq!((e.zoom(), e.view().width()), (150, 60));
}

#[test]
fn ctrl_and_the_wheel_zoom_at_the_pointer_the_wheel_scrolls_and_drawing_lands_on_the_pixel_under_it() {
    let mut e = editor(plain(2000, 1000, WHITE));
    let room = e.room();
    let at_ = (room.left + room.width() * 3 / 4, room.top + room.height() / 4);
    // (Up to 67 % the picture is not as tall as the room: centred
    // that way, so only across does the pixel stay under the pointer.)
    e.wheel(at_.0, at_.1, 1, ctrl());
    e.wheel(at_.0, at_.1, 1, ctrl());
    e.wheel(at_.0, at_.1, 1, ctrl());
    assert_eq!(e.zoom(), 100);
    let under = e.to_picture(at_.0, at_.1);
    e.wheel(at_.0, at_.1, 1, ctrl());
    assert_eq!(e.zoom(), 150);
    let now = e.to_picture(at_.0, at_.1);
    assert!((now.0 - under.0).abs() <= 1 && (now.1 - under.1).abs() <= 1, "{under:?} -> {now:?}");
    e.wheel(at_.0, at_.1, -1, ctrl());
    assert_eq!(e.zoom(), 100);
    // The wheel scrolls down, Shift across; at an end it does nothing.
    let top = e.view().top;
    assert_eq!(e.wheel(at_.0, at_.1, -1, none()), Outcome::Redraw);
    assert!(e.view().top < top);
    let left = e.view().left;
    e.wheel(at_.0, at_.1, 1, mods(true, false, false));
    assert!(e.view().left > left);
    for _ in 0..100 {
        e.wheel(at_.0, at_.1, 1, none());
    }
    assert_eq!(e.wheel(at_.0, at_.1, 1, none()), Outcome::Nothing);
    // A pen line drawn zoomed in is where the pointer went.
    let (x, y) = centre(e.room());
    let p0 = e.to_picture(x, y);
    e.pointer_down(x, y, true);
    e.pointer_move(x + 50, y);
    e.pointer_up(x + 50, y);
    assert_eq!(at(e.doc.picture(), p0.0 + 25, p0.1), COLOURS[0].0);
    // Painted, the picture stays in the canvas.
    let mut target = Surface::new(1024, 768, 32);
    target.pixels.fill(0x010203);
    let clip = crate::win32::gfx::Region::from_rect(target.bounds());
    e.paint(&mut Painter { surface: &mut target, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, true);
    let c = e.canvas();
    assert_eq!(at(&target, c.left + 20, c.top + 20), WHITE);
    assert!(e.view().left < c.left, "scrolled across");
    assert_ne!(at(&target, c.left - 2, c.top + 20), WHITE, "the window's edge, not the picture");
}

#[test]
fn the_new_tools_have_their_keys_on_their_buttons_and_in_the_words() {
    let e = editor(plain(400, 300, WHITE));
    for (tool, key) in [(Tool::Oval, "O"), (Tool::Text, "T"), (Tool::Eraser, "E")] {
        assert_eq!(panel::describe(&item(&e, Part::Tool(tool))), format!("{}, toggle button, Off, shortcut {key}", tool.name()));
    }
    let mut e = editor(plain(400, 300, WHITE));
    e.key(Key::Char('e'), none());
    assert!(e.spoken().contains("Eraser. Press on a mark to erase it whole"), "{}", e.spoken());
    e.key(Key::Char('t'), none());
    assert!(e.spoken().contains("Text, red, 20 pixels tall."), "{}", e.spoken());
    // The eraser has no colours to offer.
    e.key(Key::Char('e'), none());
    assert!(!e.items().iter().any(|i| matches!(i.id, Part::Colour(_))));
}
