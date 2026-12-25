//! Tests of where a file dialog comes up (`filedlg_place`): Windows'
//! own places and sizes (`testdata/filedlg2253-windows.txt`) replayed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2253-windows.txt");

/// "X,Y WxH" after `label` in `line`.
fn rect_after(line: &str, label: &str) -> Option<(i32, i32, i32, i32)> {
    let rest = &line[line.find(label)? + label.len()..];
    let mut words = rest.split_whitespace();
    let (x, y) = words.next()?.split_once(',')?;
    let (w, h) = words.next()?.split_once('x')?;
    Some((x.parse().ok()?, y.parse().ok()?, w.parse().ok()?, h.parse().ok()?))
}

/// "WxH" after `label` in `line`.
fn size_after(line: &str, label: &str) -> Option<(i32, i32)> {
    let rest = &line[line.find(label)? + label.len()..];
    let (w, h) = rest.split_whitespace().next()?.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// One dialog Windows showed: the round's name, the screen, the work
/// area, the owner's client area's corner (None: no owner), where the
/// dialog was at its first event (the item dialogs') and when shown.
#[derive(Debug)]
struct Shown {
    round: String,
    screen: (i32, i32),
    work: Rect,
    owner: Option<(i32, i32)>,
    first: Option<(i32, i32, i32, i32)>,
    shown: (i32, i32, i32, i32),
}

/// The first-time rounds of the measurement, each with its work area.
fn rounds() -> Vec<Shown> {
    let mut all: Vec<Shown> = Vec::new();
    let (mut screen, mut owner) = ((0, 0), None);
    let mut open = false;
    for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        if line.starts_with("screen ") {
            screen = size_after(line, "screen ").unwrap();
        } else if line.starts_with("  owner made:") {
            // Its client area's corner: the frame at the left, the frame
            // and the caption at the top.
            let (x, y, w, h) = rect_after(line, "window ").unwrap();
            let (cw, ch) = size_after(line, "client ").unwrap();
            let frame = (w - cw) / 2;
            owner = Some((x + frame, y + h - ch - frame));
        } else if let Some(rest) = line.strip_prefix("round ") {
            let name = rest.split(':').next().unwrap();
            // (The grown dialog and the ones made only for their
            // controls are not placements of their own.)
            open = !name.contains("grow") && !name.contains("readonly") && !name.contains("open-mid");
            if open {
                let owner = if rest.contains("no owner") { None } else { owner };
                all.push(Shown { round: name.into(), screen, work: Rect::new(0, 0, 0, 0), owner, first: None, shown: (0, 0, 0, 0) });
            }
        } else if open {
            let last = all.last_mut().unwrap();
            if line.starts_with("  at the first OnFolderChange:") {
                last.first = rect_after(line, "window ");
            } else if line.starts_with("  shown:") {
                last.shown = rect_after(line, "window ").unwrap();
            } else if line.starts_with("  monitor ") {
                let (x, y, w, h) = rect_after(line, "work ").unwrap();
                last.work = Rect::new(x, y, x + w, y + h);
            }
        }
    }
    all
}

/// An Explorer-style GetSaveFileName dialog is where `origin` says, on
/// both screens: at the screen's corner without an owner, at the owner's
/// client area's corner (an owner smaller than the dialog, a larger
/// one), pulled back into the work area from an owner in the screen's
/// corner.
#[test]
fn an_explorer_style_dialog_comes_up_at_its_owners_client_corner() {
    let classic: Vec<Shown> = rounds().into_iter().filter(|r| r.round.starts_with("classic")).collect();
    assert_eq!(classic.len(), 8, "four owners on two screens");
    for r in &classic {
        let (x, y, w, h) = r.shown;
        assert_eq!(origin(r.owner, (w, h), r.work), (x, y), "{r:?}");
    }
    let corner = classic.iter().find(|r| r.round == "classic-hook-corner" && r.screen == (1920, 1080)).unwrap();
    assert_eq!(corner.owner, Some((1508, 751)));
    assert_eq!((corner.shown.0, corner.shown.1), (1920 - 571, 1032 - 4 - 424), "the work area's right edge, 4 above its bottom");
    assert_eq!(classic.iter().filter(|r| r.owner.is_none()).map(|r| (r.shown.0, r.shown.1)).collect::<Vec<_>>(), [(0, 0), (0, 0)]);
}

/// An item dialog's first size is half the screen, 625 x 480 at least,
/// and its place its owner's client area's corner as a window of
/// 664 x 510 would be pulled into the work area, then moved inside it
/// at its own size.
#[test]
fn an_item_dialog_comes_up_half_the_screen_at_its_owners_client_corner() {
    let items: Vec<Shown> = rounds().into_iter().filter(|r| !r.round.starts_with("classic")).collect();
    assert_eq!(items.len(), 14, "seven rounds on two screens");
    for r in &items {
        assert_eq!(item_place(r.owner, r.screen, r.work, 96), r.shown, "{r:?}");
        let first = r.first.unwrap();
        assert_eq!(origin(r.owner, (first.2, first.3), r.work), (first.0, first.1), "placed as 664 x 510: {r:?}");
    }
    let sizes: Vec<_> = items.iter().map(|r| (r.screen, (r.shown.2, r.shown.3))).collect();
    assert!(sizes.iter().all(|&(screen, size)| size == if screen == (1024, 768) { (625, 480) } else { (960, 540) }), "{sizes:?}");
    // The owner in the corner of 1920 x 1080: the dialog reaches the
    // work area's very corner.
    let corner = items.iter().find(|r| r.round == "save-corner" && r.screen == (1920, 1080)).unwrap();
    assert_eq!(corner.shown, (960, 492, 960, 540));
}

/// At 125 %: a program that is not DPI aware has a screen of 1536 x 864
/// and sizes at 96 DPI; an aware one the whole 1920 x 1080 and the
/// smallest size scaled (781 x 600). Never more than the work area.
#[test]
fn an_item_dialogs_size_follows_the_screen_and_the_dpi() {
    let work = |w: i32, h: i32| Rect::new(0, 0, w, h - 40);
    assert_eq!(item_size((1920, 1080), work(1920, 1080), 96), (960, 540));
    assert_eq!(item_size((1536, 864), work(1536, 864), 96), (768, 480));
    assert_eq!(item_size((1920, 1080), work(1920, 1080), 120), (960, 600));
    assert_eq!(item_size((1024, 768), work(1024, 768), 96), (625, 480));
    assert_eq!(item_size((640, 480), work(640, 480), 96), (625, 440), "a small screen: its work area");
    assert_eq!(item_size((3840, 2160), work(3840, 2160), 192), (1920, 1080));
    // An owner at the screen's corner: the dialog stays on the screen.
    assert_eq!(item_place(Some((600, 400)), (640, 480), work(640, 480), 96), (0, 0, 625, 440));
    assert_eq!(item_place(Some((1800, 900)), (1920, 1080), work(1920, 1080), 120), (960, 398, 960, 600));
    assert_eq!(origin(Some((-50, -20)), (300, 200), work(1024, 768)), (0, 0), "not past the work area's corner");
}
