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

const KEPT: &str = include_str!("testdata/filedlg2315-windows.txt");

/// A window's place and its client area's corner, from a line with
/// "window X,Y WxH client WxH".
fn window_and_corner(line: &str) -> ((i32, i32), (i32, i32)) {
    let (x, y, w, h) = rect_after(line, "window ").unwrap();
    let (cw, ch) = size_after(line, "client ").unwrap();
    let frame = (w - cw) / 2;
    ((x, y), (x + frame, y + h - ch - frame))
}

/// One item dialog of the measurement of kept places.
#[derive(Debug, Default)]
struct KeptRound {
    name: String,
    /// Whose places it comes up by: the program (its group), or a GUID.
    client: String,
    save: bool,
    /// Its owner's window's place and client corner.
    owner: Option<((i32, i32), (i32, i32))>,
    shown: (i32, i32, i32, i32),
    /// Where it was when it closed.
    closed: (i32, i32, i32, i32),
    /// The track sizes it gave WM_GETMINMAXINFO, where asked.
    track: Option<((i32, i32), (i32, i32))>,
    /// Sized to 100 x 100, what it became.
    least: Option<(i32, i32)>,
}

fn kept_rounds() -> Vec<KeptRound> {
    let mut all: Vec<KeptRound> = Vec::new();
    let mut program = "";
    // The owner the group made first ("owner A") and the one made last.
    let (mut first, mut last) = (None, None);
    for line in KEPT.lines().filter(|l| !l.starts_with('#')) {
        if let Some(group) = line.strip_prefix("group ") {
            program = group.trim_end_matches("-again");
            (first, last) = (None, None);
        } else if line.starts_with("  owner made:") {
            last = Some(window_and_corner(line));
            first = first.or(last);
        } else if line.starts_with("  owner A moved:") {
            first = Some(window_and_corner(line));
        } else if let Some(rest) = line.strip_prefix("round ") {
            let (name, asked) = rest.rsplit_once(": ").unwrap();
            let guid = ["guid one", "guid two"].into_iter().find(|g| name.contains(g));
            let owner = if asked.contains("no owner") {
                None
            } else if name.contains("owner A") {
                first
            } else {
                last
            };
            // (A GUID's places are any program's; the two probes' GUIDs
            // are not the same ones.)
            let client = match guid {
                Some(guid) => format!("{} of {}", guid, if program == "seq" { "filedlg2253.c" } else { "filedlg2314.c" }),
                None => program.to_string(),
            };
            all.push(KeptRound { name: name.into(), client, save: asked.contains("Save"), owner, ..KeptRound::default() });
        } else {
            let round = all.last_mut().unwrap();
            if line.starts_with("  shown:") {
                round.shown = rect_after(line, "window ").unwrap();
                round.closed = round.shown;
            } else if line.starts_with("  after SetWindowPos 100x100") {
                let (_, _, w, h) = rect_after(line, "window ").unwrap();
                round.least = Some((w, h));
            } else if line.starts_with("  after SetWindowPos") {
                round.closed = rect_after(line, "window ").unwrap();
            } else if line.starts_with("  WM_GETMINMAXINFO") {
                round.track = Some((size_after(line, "min track ").unwrap(), size_after(line, "max track ").unwrap()));
            } else {
                assert!(line.starts_with("  monitor 0,0 1024x768 work 0,0 1024x720") || line == "  ClearClientData=80004005", "a line the test does not know: {line}");
            }
        }
    }
    all
}

/// Every item dialog of the measurement comes up where and as big as
/// Windows' did, each leaving its place as it closed (all were
/// cancelled): the size is always the one left; the corner too without
/// an owner or with an owner whose window is where the last dialog's
/// was (a smaller one in the same place counts as the same), else the
/// owner's client corner, pulled into the work area; a program started
/// again, Open after Save As and Save As after Open find the place; a
/// client GUID has its own, which ClearClientData leaves; a Save As
/// closed lower than Open can be leaves Open's place alone and comes up
/// as it was itself.
#[test]
fn an_item_dialog_comes_up_as_the_last_one_closed() {
    use crate::win32::filedlg_kept::Places;
    let all = kept_rounds();
    assert_eq!(all.len(), 9 + 27 + 4 + 12 + 3 + 5 + 3, "the rounds kept");
    let work = Rect::new(0, 0, 1024, 720);
    let mut clients: std::collections::BTreeMap<String, Places> = std::collections::BTreeMap::new();
    for round in &all {
        let places = clients.entry(round.client.clone()).or_default();
        let (at, corner) = (round.owner.map(|o| o.0), round.owner.map(|o| o.1));
        let shown = match places.of(round.save) {
            Some(kept) => item_place_kept(&kept, corner, at, work, 96),
            None => item_place(corner, (1024, 768), work, 96),
        };
        assert_eq!(shown, round.shown, "{round:?} after {places:?}");
        places.closed(round.save, Place { rect: round.closed, owner: at }, item_least(false, 96).1);
        if let Some(track) = round.track {
            assert_eq!(track, (item_least(round.save, 96), (work.width(), work.height())), "{round:?}");
        }
        if let Some(least) = round.least {
            assert_eq!(least, item_least(true, 96), "{round:?}");
        }
    }
    let shown = |name: &str| all.iter().find(|r| r.name.starts_with(name)).unwrap_or_else(|| panic!("no round {name}")).shown;
    assert_eq!((shown("seq-1 "), shown("seq-2 "), shown("seq-3 ")), ((28, 41, 625, 480), (10, 10, 700, 500), (10, 10, 700, 500)));
    assert_eq!((shown("seq-6 "), shown("seq-9 ")), ((28, 41, 625, 480), (324, 206, 700, 500)), "a new GUID; another owner");
    assert_eq!((shown("place-3-b "), shown("place-7-b "), shown("place-n1 ")), ((10, 10, 625, 200), (38, 41, 625, 200), (28, 41, 700, 400)));
    assert_eq!((shown("again-1 "), shown("again-2 ")), ((40, 60, 640, 300), (324, 206, 700, 400)), "the program again: Save As, Open");
    assert_eq!((shown("k4 "), shown("k5 "), shown("k12 "), shown("o4 ")), ((50, 50, 700, 400), (60, 60, 640, 300), (90, 90, 800, 420), (75, 75, 730, 330)));
}

/// The least sizes follow the DPI, as the dialog's first size does.
#[test]
fn an_item_dialogs_least_size_is_saves_or_opens() {
    assert_eq!((item_least(true, 96), item_least(false, 96)), ((625, 182), (625, 306)));
    assert_eq!((item_least(true, 120), item_least(false, 192)), ((781, 228), (1250, 612)));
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
