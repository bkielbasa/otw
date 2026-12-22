#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A list view's state as lv977.c and lv989.c print it, but for its
/// style and GetScrollInfo's answer (#989): its client area, each
/// bar's range, page and position, its origin and LVM_GETVIEWRECT
/// (#1085).
fn lv_state(ctx: &ApiContext, program: &mut Program, list: u32) -> String {
    let (width, height) = client_size(ctx, list);
    let bar = |index: usize| {
        let (min, max, pos, page) = list_bar(ctx, list, index);
        format!("{min}..{max} page {page} pos {pos}")
    };
    let (h, v) = (bar(0), bar(1));
    let (x, y) = lv_origin(ctx, program, list);
    let (got, view) = lv_view(ctx, program, list);
    format!("[client {width} x {height}; H {h}; V {v}; origin {x},{y}; view {got}: {} {} {} {}]", view.0, view.1, view.2, view.3)
}

/// LVM_GETVIEWRECT's answer and its rectangle (7777 where the list
/// writes nothing).
pub(super) fn lv_view(ctx: &ApiContext, program: &mut Program, list: u32) -> (u32, (i32, i32, i32, i32)) {
    for offset in [0, 4, 8, 12] {
        program.write_u32(0x7_0200 + offset, 7777).unwrap();
    }
    let got = listview_proc(ctx, program, list, 0x1022, 0, 0x7_0200);
    let mut at = |offset: u32| program.read_u32(0x7_0200 + offset).unwrap() as i32;
    (got, (at(0), at(4), at(8), at(12)))
}

/// An oracle's state line as `lv_state` prints it: without the style
/// and GetScrollInfo's answers.
fn oracle_state(line: &str) -> String {
    let Some(start) = line.find(" [style ") else { return line.to_string() };
    let inner = &line[start + 2..line.rfind(']').unwrap()];
    let parts: Vec<String> = inner
        .split("; ")
        .map(|part| match part.strip_prefix("style ") {
            Some(rest) => rest[rest.find(' ').unwrap() + 1..].to_string(),
            None if part.starts_with("H ") || part.starts_with("V ") => format!("{}{}", &part[..2], &part[part.find(": ").unwrap() + 2..]),
            None => part.to_string(),
        })
        .collect();
    format!("{} [{}]", &line[..start], parts.join("; "))
}

/// The labels as wide as Windows' system font has them (#989): the
/// test's font is not it ("item 3" 28 wide, Windows' 33), and where
/// the items reach moves the origin. Each label one line, its text
/// and 4 wide; the bars follow.
pub(super) fn windows_labels(ctx: &ApiContext, program: &mut Program, list: u32, widths: &[i32]) {
    let font = ListFont::of(ctx, list);
    with_list(ctx, list, |kept| {
        kept.widths = Some((font.handle, widths.to_vec()));
        kept.boxes = Some((font.handle, widths.iter().map(|&width| LabelBox { width: width + 4, folded: 1, lines: 1 }).collect()));
    });
    sync_list_scroll(ctx, program, list);
}

/// LVM_SETITEMPOSITION32.
pub(super) fn set_position32(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, (x, y): (i32, i32)) {
    program.write_u32(0x7_0100, x as u32).unwrap();
    program.write_u32(0x7_0104, y as u32).unwrap();
    assert_eq!(listview_proc(ctx, program, list, 0x1031, index, 0x7_0100), 1);
}

/// The lines lv989.c prints of a list's state and its items' points.
fn lv989_lines(ctx: &ApiContext, program: &mut Program, list: u32, what: &str, count: u32) -> [String; 2] {
    let state = format!("  {what}: {}", lv_state(ctx, program, list));
    let points: Vec<String> = (0..count).map(|index| lv_position(ctx, program, list, index).1).map(|(x, y)| format!("{x},{y}")).collect();
    [state, format!("  {what}: points {}", points.join(" "))]
}

/// The lines of `section` of lv989-windows.txt (from its title to
/// the next title), the states as `oracle_state` gives them.
fn lv989_section(title: &str) -> Vec<String> {
    const ORACLE: &str = include_str!("../../testdata/lv989-windows.txt");
    let lines: Vec<&str> = ORACLE.lines().collect();
    let start = lines.iter().position(|line| line.starts_with(title)).unwrap_or_else(|| panic!("{title}"));
    lines[start + 1..].iter().take_while(|line| line.starts_with(' ')).map(|line| oracle_state(line)).collect()
}

/// Where two lists of lines part, if they do.
fn first_difference(otw: &[String], windows: &[String]) -> Option<String> {
    let at = otw.iter().zip(windows).position(|(a, b)| a != b).or((otw.len() != windows.len()).then(|| otw.len().min(windows.len())))?;
    Some(format!("line {at}:\n  OTW:     {:?}\n  Windows: {:?}", otw.get(at), windows.get(at)))
}

/// #989 (Windows Server 2022 and 2025, windows-oracle run 50504499585
/// of scripts/windows-oracle/lv989.c, kept as
/// testdata/lv989-windows.txt; the two the same): large and small
/// icons' view rectangle is their items' bounds and the origin, taken
/// again when an item moves, and the bars count from its left and top.
/// An item at -20,2 among large icons of 75 (bounds from -28) gives a
/// view 166 wide that fits the client area but reaches left of it:
/// SB_HORZ 0..165 page 166, not shown, and the origin goes to -28; one
/// at -50,2 needs the bar, 0..195 page 169, whose last position, 27,
/// leaves the origin at -31. The origin stays where it is when the
/// item comes back (the view then from -31, the bar 0..0 page 1, or
/// as it was set when never shown), LVM_SCROLL and the bars move it
/// from there, LVM_ARRANGE arranges from it.
#[test]
fn icons_left_of_or_above_0_move_the_origin_there() {
    let (ctx, mut program, _) = program_list(4, 0);
    let mut otw = Vec::new();
    let mut windows = Vec::new();
    for (title, style, width, height) in [(" LVS_ICON 190 x 150:", LVS_ICON, 190, 150), (" LVS_ICON 400 x 300:", LVS_ICON, 400, 300), (" LVS_SMALLICON 190 x 150:", LVS_SMALLICON, 190, 150), (" LVS_SMALLICON 400 x 300:", LVS_SMALLICON, 400, 300)] {
        let section = lv989_section("an item left of 0 and back");
        let start = section.iter().position(|line| line == title).unwrap();
        windows.extend(section[start + 1..].iter().take_while(|line| line.starts_with("  ")).cloned());
        let list = faced(&ctx, sized_list(&ctx, &mut program, style, width, height));
        if style == LVS_ICON {
            listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0020, 32));
        }
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        windows_labels(&ctx, &mut program, list, &[33; 6]);
        otw.extend(lv989_lines(&ctx, &mut program, list, "before", 6));
        for (x, y) in [(-20, 2), (-50, 2), (-10, -30), (30, 2), (300, 2), (150, 200), (-30, -10)] {
            set_position32(&ctx, &mut program, list, 3, (x, y));
            otw.extend(lv989_lines(&ctx, &mut program, list, &format!("item 3 at {x},{y}"), 6));
        }
        listview_proc(&ctx, &mut program, list, 0x1014, 5, 5);
        otw.extend(lv989_lines(&ctx, &mut program, list, "LVM_SCROLL 5,5", 6));
        listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
        listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
        otw.extend(lv989_lines(&ctx, &mut program, list, "SB_LEFT, SB_TOP", 6));
        set_position32(&ctx, &mut program, list, 3, (96, 2));
        otw.extend(lv989_lines(&ctx, &mut program, list, "item 3 at 96,2", 6));
        listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
        otw.extend(lv989_lines(&ctx, &mut program, list, "arranged", 6));
    }
    // LVS_NOLABELWRAP: a label of 111 centred on a cell of 43 from 0
    // starts at -34, and the origin with it; arranged, "x" goes under
    // it, the cells beside it overlapping it.
    windows.extend(lv989_section("LVS_NOLABELWRAP"));
    let list = faced(&ctx, sized_list(&ctx, &mut program, LVS_ICON | LVS_NOLABELWRAP, 150, 100));
    insert_item(&ctx, &mut program, list, Some("wide label number 0"), 0, 0, 0);
    windows_labels(&ctx, &mut program, list, &[107]);
    otw.extend(lv989_lines(&ctx, &mut program, list, "one", 1));
    for (x, y) in [(60, 2), (21, 2)] {
        set_position32(&ctx, &mut program, list, 0, (x, y));
        otw.extend(lv989_lines(&ctx, &mut program, list, &format!("at {x},{y}"), 1));
    }
    insert_item(&ctx, &mut program, list, Some("x"), 1, 0, 0);
    windows_labels(&ctx, &mut program, list, &[107, 5]);
    otw.extend(lv989_lines(&ctx, &mut program, list, "and x", 2));
    listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
    otw.extend(lv989_lines(&ctx, &mut program, list, "arranged", 2));
    assert_eq!(first_difference(&otw, &windows), None);
}

/// #989 (the same run): LVM_ARRANGE puts an item in each cell from the
/// first but one that overlaps the item placed before it as that one
/// shows, scrolled by the origin: with the origin at -28 (an item
/// moved to -20 among large icons of 75) every other cell, at -13 (an
/// item at -5) none. Six large icons in views 190, 250, 320 and 400
/// wide, one moved to a point left of or above 0.
#[test]
fn arranging_skips_the_cells_the_item_before_shows_on() {
    let (ctx, mut program, _) = program_list(4, 0);
    let section = lv989_section("LVM_ARRANGE after an item at a negative point");
    let mut otw = Vec::new();
    let mut windows = Vec::new();
    let mut cases = 0;
    for (at, title) in section.iter().enumerate().filter(|(_, line)| !line.starts_with("  ")) {
        // " W x H, item 3 at X,Y:"
        let numbers: Vec<i32> = title.trim().trim_end_matches(':').replace(" x ", " ").replace(", item 3 at ", " ").replace(',', " ").split(' ').map(|n| n.parse().unwrap()).collect();
        let [width, height, x, y] = numbers[..] else { panic!("{title}") };
        windows.extend(section[at + 1..].iter().take_while(|line| line.starts_with("  ")).cloned());
        let list = sized_list(&ctx, &mut program, LVS_ICON, width, height);
        listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0020, 32));
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        otw.extend(lv989_lines(&ctx, &mut program, list, "before", 6));
        set_position32(&ctx, &mut program, list, 3, (x, y));
        otw.extend(lv989_lines(&ctx, &mut program, list, "moved", 6));
        listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
        otw.extend(lv989_lines(&ctx, &mut program, list, "arranged", 6));
        listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
        otw.extend(lv989_lines(&ctx, &mut program, list, "arranged again", 6));
        listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
        listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
        listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
        otw.extend(lv989_lines(&ctx, &mut program, list, "SB_LEFT, SB_TOP, arranged", 6));
        cases += 1;
    }
    assert_eq!(cases, 16);
    assert_eq!(first_difference(&otw, &windows), None);
}

/// #989 (the same run): LVM_ARRANGE(LVA_SNAPTOGRID) moves each item to
/// its nearest cell, half a cell or more rounding away from 0, in the
/// order arranging takes them; one that finds the one before it in
/// its row there or further on goes to the cell after it, past the
/// client area too (an item at 30,5 sends the ones at 64,2 and 107,2
/// on to 107,2 and 150,2); the bars stay as they were. Six items
/// "item N" in a view 150 x 100, arranged, then items moved: large
/// icons, LVS_ALIGNLEFT, small icons and LVS_AUTOARRANGE.
#[test]
fn lva_snaptogrid_moves_each_item_to_its_nearest_cell() {
    let (ctx, mut program, _) = program_list(4, 0);
    let section = lv989_section("LVA_SNAPTOGRID");
    let mut otw = Vec::new();
    let mut windows = Vec::new();
    for (at, title) in section.iter().enumerate().filter(|(_, line)| !line.starts_with("  ")) {
        // " STYLE, I at X,Y, I at X,Y:"
        let mut parts = title.trim().trim_end_matches(':').split(", ");
        let style = match parts.next().unwrap() {
            "LVS_ICON" => LVS_ICON,
            "LVS_ICON | LVS_ALIGNLEFT" => LVS_ICON | LVS_ALIGNLEFT,
            "LVS_ICON | LVS_AUTOARRANGE" => LVS_ICON | LVS_AUTOARRANGE,
            "LVS_SMALLICON" => LVS_SMALLICON,
            other => panic!("{other}"),
        };
        let moves: Vec<(u32, i32, i32)> = parts
            .map(|part| {
                let (index, point) = part.split_once(" at ").unwrap();
                let (x, y) = point.split_once(',').unwrap();
                (index.parse().unwrap(), x.parse().unwrap(), y.parse().unwrap())
            })
            .collect();
        windows.extend(section[at + 1..].iter().take_while(|line| line.starts_with("  ")).filter(|line| !line.contains(" answers ")).cloned());
        let list = sized_list(&ctx, &mut program, style, 150, 100);
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        windows_labels(&ctx, &mut program, list, &[33; 6]);
        listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
        for (index, x, y) in moves {
            set_position32(&ctx, &mut program, list, index, (x, y));
        }
        otw.extend(lv989_lines(&ctx, &mut program, list, "moved", 6));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1016, LVA_SNAPTOGRID, 0), 1, "{title}");
        otw.extend(lv989_lines(&ctx, &mut program, list, "snapped", 6));
    }
    assert_eq!(windows.len(), 96);
    assert_eq!(first_difference(&otw, &windows), None);
}

/// #976 (Windows, lvicon927.c, run 50481418143): small icons are 96
/// and their image apart until the view leaves large icons, which
/// measures them: the small images, the widest label and 12 (67 x 17
/// with images of 16 and labels of 39; 51 x 16 with none), what
/// LVM_GETITEMSPACING(TRUE) answers from then on. Large icons to
/// small ones (and back) lay the items out again from the first
/// cell; report view and back keeps their places.
#[test]
fn small_icons_are_measured_when_the_view_leaves_large_icons() {
    const ORACLE: &str = include_str!("../../testdata/lvicon927-windows.txt");
    for line in [
        "  LVS_ICON: count 12, per page 12, top index 0, column width 0, spacing 75 x 75 (small 112 x 17),",
        "  LVS_SMALLICON: count 12, per page 12, top index 0, column width 0, spacing 75 x 75 (small 67 x 17),",
        "  LVS_SMALLICON: item 1: bounds 0 17 53 34 icon 0 17 16 34 label 16 17 53 34 select 0 17 53 34\n",
        "  300 x 100, after report view and back: count 30, per page 30, top index 0, column width 0, spacing 43 x 43 (small 51 x 16),",
        "  300 x 100, after report view and back: item 2: bounds 3 43 40 66 icon 13 43 29 47 label 3 49 40 66 select 3 43 40 66\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, 0);
    let pair = |x: i32, y: i32| (x as u32) | (y as u32) << 16;
    let list = small_list(&ctx, &mut program, LVS_ICON);
    listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0120, 32));
    listview_proc(&ctx, &mut program, list, 0x1003, 1, image_list_of(&ctx, 0x00A9_0110, 16));
    for index in 0..12 {
        insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
    }
    let widest = (0..12).map(|index| ListFont::of(&ctx, list).line_width(&units(&format!("item {index}")))).max().unwrap();
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 1, 0), pair(112, 17), "before");
    assert_eq!(lv_position(&ctx, &mut program, list, 1).1, (21, 77));
    listview_proc(&ctx, &mut program, list, 0x108E, LVS_SMALLICON, 0);
    let column = 16 + widest + 12;
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 1, 0), pair(column, 17), "measured");
    let per_row = client_size(&ctx, list).0 / column;
    let second = if per_row > 1 { (column, 0) } else { (0, 17) };
    assert_eq!([0, 1].map(|index| lv_position(&ctx, &mut program, list, index).1), [(0, 0), second], "from the first cell");
    assert_eq!(lv_rect(&ctx, &mut program, list, 0, 0), (0, 0, 16 + widest.min(ListFont::of(&ctx, list).line_width(&units("item 0"))) + 4, 17));
    // Back to large icons: from the first cell again.
    listview_proc(&ctx, &mut program, list, 0x108E, LVS_ICON, 0);
    assert_eq!(lv_position(&ctx, &mut program, list, 1).1, (21, 77));
    // Report view and back: the places stay; no small images: the
    // widest label and 12.
    let list = sized_list(&ctx, &mut program, LVS_ICON, 300, 100);
    for index in 0..30 {
        insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
    }
    set_position(&ctx, &mut program, list, 2, (150, 45));
    let before: Vec<(i32, i32)> = (0..30).map(|index| lv_position(&ctx, &mut program, list, index).1).collect();
    listview_proc(&ctx, &mut program, list, 0x108E, LVS_REPORT, 0);
    listview_proc(&ctx, &mut program, list, 0x108E, LVS_ICON, 0);
    let widest = (0..30).map(|index| ListFont::of(&ctx, list).line_width(&units(&format!("item {index}")))).max().unwrap();
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 1, 0), pair(widest + 12, 16));
    assert_eq!((0..30).map(|index| lv_position(&ctx, &mut program, list, index).1).collect::<Vec<_>>(), before);
}

/// #975 (Windows, lv977.c, run 50496805347): a large icon's label
/// stays on one line, its text and 4 wide, while its text is no
/// wider than the spacing less 4; wider, it breaks into lines of that
/// room as DrawText's DT_WORDBREAK | DT_EDITCONTROL does (a word
/// wider than the room in pieces), as wide as its widest line and 4,
/// shown on 2 lines unless its item has the focus (all of them, 15
/// apart, a label of n lines n * 15 + 2 high), and a single word that
/// does not fit on one line, cut, unless focused. LVS_NOLABELWRAP
/// keeps every label on one line of its whole width, 15 high.
#[test]
fn large_icons_labels_break_into_lines() {
    const ORACLE: &str = include_str!("../../testdata/lv977-windows.txt");
    for line in [
        "  \"item 10\" (extent 39, DrawText in 39: 39 x 15): bounds 0 0 43 23 label 0 6 43 23\n",
        "  \"wide label\" (extent 53, DrawText in 39: 25 x 30): bounds 50 0 79 38 label 50 6 79 38\n",
        "  \"one two three four five six seven\" (extent 169, DrawText in 39: 35 x 90): bounds 260 0 299 38 label 260 6 299 38\n",
        "  focused \"one two three four five six seven\": bounds 260 0 299 98 label 260 6 299 98\n",
        "  \"averyveryverylongsinglewordlabel0\" (extent 185, DrawText in 39: 185 x 15): bounds 344 0 387 23 label 344 6 387 23\n",
        "  focused \"averyveryverylongsinglewordlabel0\": bounds 344 0 387 83 label 344 6 387 83\n",
        "  \"x\" (extent 5, DrawText in 39: 5 x 15): bounds 13 43 29 66 label 17 49 26 66\n",
        "  \"one two three four five six seven\" (extent 169, DrawText in 116: 98 x 30): bounds 9 120 111 158 label 9 126 111 158\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    const NOWRAP: &str = include_str!("../../testdata/lvicon927-windows.txt");
    assert!(NOWRAP.contains("  1 item \"wide label number 0\": item 0: bounds 0 0 111 21 icon 47 0 63 4 label 0 6 111 21 select 0 0 111 21\n"));
    let (ctx, mut program, _) = program_list(4, 0);
    let labels = ["item 10", "wide label", "one two three four five six seven", "averyveryverylongsinglewordlabel0", "x"];
    // Each label's rectangle (left, top, width, height) at a spacing,
    // the first focused or not, with or without LVS_NOLABELWRAP.
    let measure = |program: &mut Program, spacing: i32, focused: Option<u32>, style: u32| -> Vec<(i32, i32, i32, i32)> {
        let list = faced(&ctx, sized_list(&ctx, program, LVS_ICON | style, 400, 300));
        listview_proc(&ctx, program, list, 0x1035, 0, (spacing as u32) | (spacing as u32) << 16);
        for (index, label) in labels.iter().enumerate() {
            let state = if focused == Some(index as u32) { LVIS_FOCUSED } else { 0 };
            insert_item(&ctx, program, list, Some(label), index as u32, 0, state);
        }
        ctx.shared.borrow_mut().gui.focus_hwnd = if focused.is_some() { list } else { 0 };
        (0..labels.len() as u32).map(|index| {
            let (left, top, right, bottom) = lv_rect(&ctx, program, list, index, 2);
            (left, top, right - left, bottom - top)
        }).collect()
    };
    let font = ListFont::of(&ctx, PARENT);
    let width = |text: &str| font.line_width(&units(text));
    let pieces = |text: &str, room: i32| crate::win32::controls::centered_wrapped_extent(&|piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) }, &units(text), room);
    let plain = measure(&mut program, 43, None, 0);
    // On one line: the text and 4, a row and a pixel high, in the
    // middle of the image (no image list: a cell's 21).
    assert!(width("item 10") <= 39 && width("x") <= 39);
    assert_eq!(plain[0], (21 - (width("item 10") + 4) / 2, 6, width("item 10") + 4, 17));
    assert_eq!(plain[4].2, width("x") + 4);
    // Broken: the widest line and 4, on two lines.
    for index in [1, 2] {
        assert!(width(labels[index]) > 39);
        assert_eq!(plain[index].2..=plain[index].3, pieces(labels[index], 39).0 + 4..=32, "{}", labels[index]);
    }
    // One word: one line, as wide as its widest piece and 4.
    assert_eq!(plain[3].2..=plain[3].3, pieces(labels[3], 39).0 + 4..=17);
    // Focused: all its lines.
    for index in [2, 3] {
        let lines = pieces(labels[index], 39).1;
        assert!(lines > 2, "{}", labels[index]);
        assert_eq!(measure(&mut program, 43, Some(index as u32), 0)[index].3, lines * 15 + 2, "{}", labels[index]);
    }
    // Not focused while the list has no focus.
    let list = faced(&ctx, sized_list(&ctx, &mut program, LVS_ICON, 400, 300));
    insert_item(&ctx, &mut program, list, Some(labels[2]), 0, 0, LVIS_FOCUSED);
    ctx.shared.borrow_mut().gui.focus_hwnd = 0;
    assert_eq!(lv_rect(&ctx, &mut program, list, 0, 2).3 - lv_rect(&ctx, &mut program, list, 0, 2).1, 32);
    // A spacing of 120: room for 116.
    let wide = measure(&mut program, 120, None, 0);
    assert_eq!((wide[1].2, wide[1].3), (width(labels[1]) + 4, 17));
    assert_eq!((wide[2].2, wide[2].3), (pieces(labels[2], 116).0 + 4, 15 * pieces(labels[2], 116).1.min(2) + 2));
    // LVS_NOLABELWRAP: one line, the whole text.
    let nowrap = measure(&mut program, 43, None, LVS_NOLABELWRAP);
    assert_eq!((nowrap[2].2, nowrap[2].3), (width(labels[2]) + 4, 15));
    assert_eq!((nowrap[3].2, nowrap[3].3), (width(labels[3]) + 4, 15));
}

/// #975: a broken label is drawn line by line, 15 apart, from where
/// one line's text would be; not focused, its second line ends the
/// rest of the text cut with "...".
#[test]
fn a_broken_label_is_drawn_line_by_line() {
    let (ctx, mut program, _) = program_list(4, 0);
    let text = "one two three four five six seven";
    let list = sized_list(&ctx, &mut program, LVS_ICON, 400, 300);
    insert_item(&ctx, &mut program, list, Some(text), 0, 0, LVIS_FOCUSED);
    let font = ListFont::of(&ctx, list);
    let lines_of = |focused: bool| {
        ctx.shared.borrow_mut().gui.focus_hwnd = if focused { list } else { 0 };
        let widths = [font.line_width(&units(text))];
        let layout = IconLayout::of(&ctx, list, LVS_ICON, &font, &widths);
        let rects = layout.item(0, widths[0]);
        let lines = layout.label_lines(0, &units(text), &font);
        (rects, icon_texts(&font, &[(lines, rects, false)], focused))
    };
    let (rects, texts) = lines_of(true);
    let room = rects.label.width() - 4;
    assert!(texts.len() > 2 && texts.iter().all(|t| font.line_width(&t.text) <= room), "{:?}", texts.iter().map(|t| String::from_utf16_lossy(&t.text)).collect::<Vec<_>>());
    assert_eq!(texts.iter().map(|t| t.y - rects.label.top).collect::<Vec<_>>(), (0..texts.len() as i32).map(|n| 1 + 15 * n).collect::<Vec<_>>());
    assert_eq!(rects.label.height(), texts.len() as i32 * 15 + 2);
    assert_eq!(texts.iter().map(|t| String::from_utf16_lossy(&t.text)).collect::<Vec<_>>().join(" "), text);
    let (rects, texts) = lines_of(false);
    assert_eq!((texts.len(), rects.label.height()), (2, 32));
    assert!(String::from_utf16_lossy(&texts[1].text).ends_with("..."));
    assert!(texts.iter().all(|t| t.x == rects.label.left + 2 && t.clip == rects.label));
}

/// #978 (Windows, lvicon927.c, run 50481418143): a bar of large or
/// small icons that is not shown, and never was, keeps a window's
/// first range, 0..100 with no page, and scrolls the view by it
/// (twelve small icons in a column beside the vertical bar:
/// WM_HSCROLL SB_LINERIGHT goes 21 across, SB_PAGERIGHT no further,
/// SB_RIGHT to 100, SB_LINELEFT back to 79); LVM_GETTOPINDEX of icons
/// is 0 however they are scrolled. LVM_SCROLL after the program's own
/// SetScrollInfo goes back as far as the bar does, and on no further
/// than the bar's last position (lv977.c's LVM_ENSUREVISIBLE: the
/// same run as above).
#[test]
fn icons_scroll_by_a_bar_not_shown_and_lvm_scroll_stops_at_the_last_position() {
    const ORACLE: &str = include_str!("../../testdata/lvicon927-windows.txt");
    const LV977: &str = include_str!("../../testdata/lv977-windows.txt");
    for line in [
        "  12 items: style 50200002, client 129 x 96; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..193 page 96 pos 0\n",
        "   WM_HSCROLL SB_LINERIGHT: origin 1: 21,0, top index 0, SB_HORZ pos 21, SB_VERT pos 0; item 0 bounds -21 0 16 16\n",
        "   WM_HSCROLL SB_PAGERIGHT: origin 1: 21,0, top index 0, SB_HORZ pos 21, SB_VERT pos 0; item 0 bounds -21 0 16 16\n",
        "   WM_HSCROLL SB_RIGHT: origin 1: 100,0, top index 0, SB_HORZ pos 100, SB_VERT pos 0; item 0 bounds -100 0 -63 16\n",
        "   WM_HSCROLL SB_LINELEFT: origin 1: 79,0, top index 0, SB_HORZ pos 79, SB_VERT pos 0; item 0 bounds -79 0 -42 16\n",
        "   then SB_LINEDOWN: origin 1: 0,-29, top index 0, SB_HORZ pos 0, SB_VERT pos 21; item 0 bounds 3 29 40 52\n",
        "   then LVM_SCROLL 0,-500: origin 1: 0,-50, top index 0, SB_HORZ pos 0, SB_VERT pos 0; item 0 bounds 3 50 40 73\n",
        "   then LVM_SCROLL 0,5000: origin 1: 0,333, top index 0, SB_HORZ pos 0, SB_VERT pos 333; item 0 bounds 3 -333 40 -310\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    assert!(LV977.contains("  LVM_ENSUREVISIBLE 29: [style 50300000 client 129 x 79; H 1: 0..130 page 129 pos 0; V 1: 0..411 page 79 pos 331; origin 0,331]\n"));
    let (ctx, mut program, _) = program_list(4, 0);
    let list = faced(&ctx, small_list(&ctx, &mut program, LVS_SMALLICON));
    for index in 0..12 {
        insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
    }
    assert_eq!((list_bars(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_VSCROLL, (0, 100, 0, 0)));
    for (code, to) in [(1, 21), (3, 21), (7, 100), (0, 79), (6, 0)] {
        listview_proc(&ctx, &mut program, list, 0x0114, code, 0);
        assert_eq!((list_bar(&ctx, list, 0).2, lv_origin(&ctx, &mut program, list), lv_rect(&ctx, &mut program, list, 0, 0).0), (to, (to, 0), -to), "WM_HSCROLL code {code}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1027, 0, 0), 0, "LVM_GETTOPINDEX");
    }
    // A bar that was shown and is no longer: 0..0 with a page of 1,
    // which goes nowhere.
    let large = faced(&ctx, small_list(&ctx, &mut program, LVS_ICON));
    for index in 0..30 {
        insert_item(&ctx, &mut program, large, Some(if index == 29 { "item 29x" } else { "i" }), index, 0, 0);
    }
    assert_eq!(list_bars(&ctx, large), user::WS_VSCROLL | user::WS_HSCROLL);
    user::set_window_pos(&ctx, &mut program, large, 0, 10, 10, 300, 100, 0x14);
    assert_eq!((list_bars(&ctx, large), list_bar(&ctx, large, 0)), (user::WS_VSCROLL, (0, 0, 0, 1)));
    listview_proc(&ctx, &mut program, large, 0x0114, 7, 0);
    assert_eq!(lv_origin(&ctx, &mut program, large), (0, 0));
    // LVM_SCROLL: 29 above the items with the bar at 21 (the
    // program's own SetScrollInfo to 50, then up and down), back as
    // far as the bar goes, then down to its last position.
    let list = faced(&ctx, small_list(&ctx, &mut program, LVS_ICON));
    for index in 0..30 {
        insert_item(&ctx, &mut program, list, Some(if index == 29 { "item 29x" } else { "i" }), index, 0, 0);
    }
    assert_eq!(list_bars(&ctx, list), user::WS_VSCROLL | user::WS_HSCROLL);
    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = 50;
    for code in [0, 0, 2, 1] {
        listview_proc(&ctx, &mut program, list, 0x0115, code, 0);
    }
    assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (21, (0, -29)));
    listview_proc(&ctx, &mut program, list, 0x1014, 0, -500i32 as u32);
    assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (0, (0, -50)));
    listview_proc(&ctx, &mut program, list, 0x1014, 0, 5000);
    assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (333, (0, 333)));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1027, 0, 0), 0, "LVM_GETTOPINDEX");
}

/// #977 (the same run): an item moved before any item has its place
/// keeps the point it was given, and the others take the first free
/// cells (Windows' first of three moved to 100,50 while the view was
/// hidden: the others at 21,2 and 64,2); an item moved out of its
/// row is arranged by its new point (0 moved to 90,60 and 5 to 0,0
/// in rows of three: 5, 1, 2, 3, 4, 0).
#[test]
fn a_moved_item_keeps_its_point_and_is_arranged_by_it() {
    const ORACLE: &str = include_str!("../../testdata/lv977-windows.txt");
    for line in [
        "  shown: item 0: position 1: 100,50;",
        "  shown: item 1: position 1: 21,2;",
        "  shown: item 2: position 1: 64,2;",
        "  after LVM_ARRANGE: item 0: position 1: 107,45;",
        "  after LVM_ARRANGE: item 5: position 1: 21,2;",
        "  after LVM_ARRANGE: item 3: position 1: 21,45;",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, 0);
    let list = sized_list(&ctx, &mut program, LVS_ICON, 190, 150);
    for index in 0..3 {
        insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
    }
    assert_eq!(set_position(&ctx, &mut program, list, 0, (100, 50)), 1);
    assert_eq!([0, 1, 2].map(|index| lv_position(&ctx, &mut program, list, index).1), [(100, 50), (21, 2), (64, 2)]);
    let list = sized_list(&ctx, &mut program, LVS_ICON, 150, 100);
    for index in 0..6 {
        insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
    }
    // (Labels as wide as Windows': the one at 0,0 reaches left of the
    // client area, so the origin comes to -1, #989.)
    windows_labels(&ctx, &mut program, list, &[33; 6]);
    lv_position(&ctx, &mut program, list, 0);
    set_position(&ctx, &mut program, list, 0, (90, 60));
    set_position(&ctx, &mut program, list, 5, (0, 0));
    // (#989: the view from -18 as wide as the client area and reaching
    // past it brings the bar; the origin at -1, the bar's last; both
    // bars gone after LVM_ARRANGE leave none.)
    let states = ["  0 at 90,60 and 5 at 0,0: [client 129 x 79; H 0..145 page 129 pos 17; V 0..84 page 79 pos 2; origin -1,0]", "  after LVM_ARRANGE: [client 146 x 96; H 0..0 page 0 pos 0; V 0..0 page 0 pos 0; origin -1,0]"];
    for line in states {
        assert!(ORACLE.lines().any(|oracle| oracle_state(oracle) == line), "{line}");
    }
    // (lv977.c printed no view rectangle.)
    let state = |ctx: &ApiContext, program: &mut Program| lv_state(ctx, program, list).split_once("; view ").map(|(state, _)| format!("{state}]")).unwrap();
    assert_eq!(format!("  0 at 90,60 and 5 at 0,0: {}", state(&ctx, &mut program)), states[0]);
    listview_proc(&ctx, &mut program, list, 0x1016, 0, 0);
    let after: [(i32, i32); 6] = core::array::from_fn(|index| lv_position(&ctx, &mut program, list, index as u32).1);
    assert_eq!(after, [(107, 45), (64, 2), (107, 2), (21, 45), (64, 45), (21, 2)]);
    assert_eq!(format!("  after LVM_ARRANGE: {}", state(&ctx, &mut program)), states[1]);
}

/// #927 (Windows Server 2022 and 2025, windows-oracle runs
/// 50468784227 of wrap897.c and 50481418143 of lvicon927.c): large
/// icons 150 x 100 with WS_EX_CLIENTEDGE and no image list are three
/// to a row of 43 (the client area without its vertical bar: 146).
/// Six have no bar, seven the vertical one (0..110 page 96: to 2
/// under the last item's bottom); 30 whose last label is as wide as
/// its cell end at 131 by 412, 2 past the client area beside the
/// bar, so the horizontal bar comes too: SB_HORZ 0..130 page 129,
/// SB_VERT 0..411 page 79. A line is 21 either way (half the
/// spacing), a page the client area; the thumb goes where the bar's
/// track position says; a notch of the wheel is 2 lines with a page
/// of 79; LVM_ENSUREVISIBLE puts the last item's bottom on the
/// client's and one above it at the top; LVM_SCROLL is pixels. The
/// view goes as far as its bar does, from where it is: after the
/// program's own SetScrollInfo (pos 50) a line down gives 71 with
/// the view 21 down, and the thumb dragged to the top leaves the
/// view 50 above its items (LVM_GETORIGIN's y -50). The icons keep
/// their places when the view is made 300 wide (SB_VERT still
/// 0..411), but with LVS_AUTOARRANGE (six to a row: 0..196) or
/// after LVM_ARRANGE. With LVS_ALIGNLEFT they go down, two to a
/// column, and the view scrolls across (SB_HORZ 0..646 page 146).
#[test]
fn large_icons_scroll_both_ways_and_keep_their_places() {
    const WRAP: &str = include_str!("../../../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
    const ORACLE: &str = include_str!("../../testdata/lvicon927-windows.txt");
    for line in [
        "  6 items: style 50000000, client 146 x 96 at 2,2; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
        "  7 items: style 50200000, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..110 page 96 pos 0\n",
        "  30 items: count 30, per page 30, top index 0, spacing 43 x 43 (small 96 x 16), origin 1: 0,0, view rect 1: 0 0 131 412; item 0: bounds 3 0 40 23 icon 13 0 29 4 label 3 6 40 23; item 1: bounds 46 0 83 23; item 4: bounds 46 43 83 66; item 29: bounds 86 387 129 410\n",
        "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 21, track pos 21, top index 0, origin 0,21\n",
        "   WM_VSCROLL code 3, the message's position 0; the bar's pos 21, track pos 21; after it pos 100, track pos 100, top index 0, origin 0,100\n",
        "   WM_VSCROLL code 5, the message's position 200; the bar's pos 100, track pos 100; after it pos 100, track pos 100, top index 0, origin 0,100\n",
        "   WM_VSCROLL code 7, the message's position 0; the bar's pos 100, track pos 100; after it pos 333, track pos 333, top index 0, origin 0,333\n",
        "   WM_VSCROLL code 0, the message's position 0; the bar's pos 333, track pos 333; after it pos 312, track pos 312, top index 0, origin 0,312\n",
        "   WM_VSCROLL code 2, the message's position 0; the bar's pos 312, track pos 312; after it pos 233, track pos 233, top index 0, origin 0,233\n",
        "  after LVM_ENSUREVISIBLE 29: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 331\n",
        "  after LVM_ENSUREVISIBLE 13: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 172\n",
        "  after LVM_SCROLL 0,40: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 40\n",
        "  after a wheel notch down: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 42\n",
        "  then SB_LINEDOWN: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 71\n",
        "   WM_VSCROLL code 5, the message's position 178; the bar's pos 0, track pos 178; after it pos 178, track pos 178,",
        "  LVS_ALIGNLEFT, 30 items: style 50100800, client 146 x 79 at 2,2; SB_HORZ 1: 0..646 page 146 pos 0; SB_VERT 1: 0..100 page 0 pos 0\n",
        "  LVS_ALIGNLEFT, 30 items: count 30, per page 30, top index 0, spacing 43 x 43 (small 96 x 16), origin 1: 0,0, view rect 1: 0 0 647 79; item 0: bounds 3 0 40 23 icon 13 0 29 4 label 3 6 40 23; item 1: bounds 3 43 40 66; item 4: bounds 89 0 126 23; item 29: bounds 602 43 645 66\n",
    ] {
        assert!(WRAP.contains(line), "{line}");
    }
    for line in [
        "  30 items: style 50300000, client 129 x 79; SB_HORZ 1: 0..130 page 129 pos 0; SB_VERT 1: 0..411 page 79 pos 0\n",
        "   WM_HSCROLL SB_LINERIGHT: origin 1: 2,0, top index 0, SB_HORZ pos 2, SB_VERT pos 0; item 0 bounds 1 0 38 23\n",
        "  300 x 100: style 50200000, client 279 x 96; SB_HORZ 1: 0..0 page 1 pos 0; SB_VERT 1: 0..411 page 96 pos 0\n",
        "  300 x 100: item 29: bounds 86 387 129 410 icon 99 387 115 391 label 86 393 129 410 select 86 387 129 410\n",
        "  300 x 100: style 50200100, client 279 x 96; SB_HORZ 1: 0..0 page 1 pos 0; SB_VERT 1: 0..196 page 96 pos 0\n",
        "  300 x 100: item 29: bounds 215 172 258 195 icon 228 172 244 176 label 215 178 258 195 select 215 172 258 195\n",
        "  100 x 100: style 50300100, client 79 x 79; SB_HORZ 1: 0..87 page 79 pos 0; SB_VERT 1: 0..626 page 79 pos 0\n",
        "  100 x 100: item 29: bounds 43 602 86 625 icon 56 602 72 606 label 43 608 86 625 select 43 602 86 625\n",
        "   SetScrollInfo(SB_VERT, pos 50): origin 1: 0,0, top index 0, SB_HORZ pos 0, SB_VERT pos 50; item 0 bounds 3 0 40 23\n",
        "   then SB_LINEUP: origin 1: 0,-21, top index 0, SB_HORZ pos 0, SB_VERT pos 29; item 0 bounds 3 21 40 44\n",
        "   WM_HSCROLL SB_LINERIGHT: origin 1: 21,0, top index 0, SB_HORZ pos 21, SB_VERT pos 0; item 0 bounds -18 0 19 23\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, 0);
    // Windows' "item N" is 37 wide with its margins, and 43 from
    // "item 10" on (39 of text, all a spacing of 43 leaves it on one
    // line, #975). Here the labels are short, but the last, which
    // is that wide.
    const WIDE: &str = "item 29x";
    let fill = |program: &mut Program, list: u32, from: u32| {
        let font = ListFont::of(&ctx, list);
        assert!(font.line_width(&units("i")) + 4 <= 37 && font.line_width(&units(WIDE)) == 39);
        for index in from..30 {
            insert_item(&ctx, program, list, Some(if index == 29 { WIDE } else { "i" }), index, 0, 0);
        }
    };
    let list = faced(&ctx, small_list(&ctx, &mut program, LVS_ICON));
    for index in 0..6 {
        insert_item(&ctx, &mut program, list, Some("i"), index, 0, 0);
    }
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "6 items");
    insert_item(&ctx, &mut program, list, Some("i"), 6, 0, 0);
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 1), list_bar(&ctx, list, 0)), (user::WS_VSCROLL, (129, 96), (0, 110, 0, 96), (0, 100, 0, 0)), "7 items");
    assert_eq!((lv_rect(&ctx, &mut program, list, 4, 1), lv_rect(&ctx, &mut program, list, 6, 1)), ((56, 43, 72, 47), (13, 86, 29, 90)), "three to a row");
    fill(&mut program, list, 7);
    let both = user::WS_VSCROLL | user::WS_HSCROLL;
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0), list_bar(&ctx, list, 1)), (both, (129, 79), (0, 130, 0, 129), (0, 411, 0, 79)), "30 items");
    assert_eq!([0, 1, 2].map(|part| lv_rect(&ctx, &mut program, list, 29, part)), [(86, 387, 129, 410), (99, 387, 115, 391), (86, 393, 129, 410)]);
    let pos = |bar: usize| list_bar(&ctx, list, bar).2;
    for (code, to) in [(1, 21), (3, 100), (5 | 200 << 16, 100), (4 | 200 << 16, 100), (7, 333), (1, 333), (0, 312), (2, 233), (6, 0)] {
        listview_proc(&ctx, &mut program, list, 0x0115, code, 0);
        assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (to, (0, to)), "WM_VSCROLL code {code}");
    }
    assert_eq!(lv_rect(&ctx, &mut program, list, 0, 1), (13, 0, 29, 4));
    // Across: a line is 21, and there are 2 to go.
    for (code, to) in [(1, 2), (3, 2), (0, 0), (7, 2), (6, 0)] {
        listview_proc(&ctx, &mut program, list, 0x0114, code, 0);
        assert_eq!((pos(0), lv_origin(&ctx, &mut program, list)), (to, (to, 0)), "WM_HSCROLL code {code}");
    }
    // The thumb dragged: to the bar's track position.
    drag_thumb(&ctx, &mut program, list, true, 178);
    assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (178, (0, 178)));
    // LVM_ENSUREVISIBLE: the last item's bottom on the client's, one
    // above's top on its top; nothing across (#978: wrap897's "pos
    // 2" across was where its bar already was; lv977.c, run
    // 50496805347, from 0: still 0).
    listview_proc(&ctx, &mut program, list, 0x1013, 29, 0);
    assert_eq!((pos(1), pos(0)), (331, 0));
    listview_proc(&ctx, &mut program, list, 0x1013, 13, 0);
    assert_eq!(pos(1), 172);
    listview_proc(&ctx, &mut program, list, 0x1013, 0, 0);
    assert_eq!((pos(1), pos(0)), (0, 0));
    // LVM_SCROLL: pixels. The wheel: 2 lines of a page of 79.
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1014, 0, 40), 1);
    assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (40, (0, 40)));
    listview_proc(&ctx, &mut program, list, 0x1014, 0, -40i32 as u32);
    wheel(&ctx, &mut program, list, -1);
    assert_eq!(pos(1), 42);
    wheel(&ctx, &mut program, list, 1);
    assert_eq!(pos(1), 0);
    // The program's own SetScrollInfo stays, and the view where it
    // was; then each moves by what the bar does, the view out of its
    // items too.
    let program_sets = |program: &mut Program, to: i32| {
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = to;
        listview_proc(&ctx, program, list, 0x1004, 0, 0);
    };
    program_sets(&mut program, 50);
    assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (50, (0, 0)), "not put back");
    listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
    assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (71, (0, 21)), "SB_LINEDOWN");
    drag_thumb(&ctx, &mut program, list, true, 0);
    assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (0, (0, -50)), "the thumb dragged to the top");
    assert_eq!(lv_rect(&ctx, &mut program, list, 0, 1), (13, 50, 29, 54), "the items 50 down");
    listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
    assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (333, (0, 283)));
    listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
    program_sets(&mut program, 50);
    listview_proc(&ctx, &mut program, list, 0x0115, 0, 0);
    assert_eq!((pos(1), lv_origin(&ctx, &mut program, list)), (29, (0, -50 - 21)), "SB_LINEUP");

    // The icons keep their places when the view's size changes.
    let kept = faced(&ctx, small_list(&ctx, &mut program, LVS_ICON));
    fill(&mut program, kept, 0);
    assert_eq!(lv_rect(&ctx, &mut program, kept, 29, 0), (86, 387, 129, 410));
    user::set_window_pos(&ctx, &mut program, kept, 0, 10, 10, 300, 100, 0x14);
    assert_eq!((list_bars(&ctx, kept), client_size(&ctx, kept), list_bar(&ctx, kept, 1)), (user::WS_VSCROLL, (279, 96), (0, 411, 0, 96)), "300 x 100");
    assert_eq!(lv_rect(&ctx, &mut program, kept, 29, 0), (86, 387, 129, 410));
    // LVM_ARRANGE: six to a row.
    assert_eq!(listview_proc(&ctx, &mut program, kept, 0x1016, 0, 0), 1);
    assert_eq!((lv_rect(&ctx, &mut program, kept, 29, 0), list_bar(&ctx, kept, 1)), ((215, 172, 258, 195), (0, 196, 0, 96)));
    // LVS_AUTOARRANGE: at once, each time.
    let auto = faced(&ctx, small_list(&ctx, &mut program, LVS_ICON | LVS_AUTOARRANGE));
    fill(&mut program, auto, 0);
    assert_eq!((lv_rect(&ctx, &mut program, auto, 29, 0), list_bar(&ctx, auto, 0), list_bar(&ctx, auto, 1)), ((86, 387, 129, 410), (0, 130, 0, 129), (0, 411, 0, 79)));
    user::set_window_pos(&ctx, &mut program, auto, 0, 10, 10, 300, 100, 0x14);
    assert_eq!((list_bars(&ctx, auto), client_size(&ctx, auto), list_bar(&ctx, auto, 1)), (user::WS_VSCROLL, (279, 96), (0, 196, 0, 96)));
    assert_eq!([0, 1, 2].map(|part| lv_rect(&ctx, &mut program, auto, 29, part)), [(215, 172, 258, 195), (228, 172, 244, 176), (215, 178, 258, 195)]);
    user::set_window_pos(&ctx, &mut program, auto, 0, 10, 10, 100, 100, 0x14);
    assert_eq!((list_bars(&ctx, auto), client_size(&ctx, auto), list_bar(&ctx, auto, 0), list_bar(&ctx, auto, 1)), (both, (79, 79), (0, 87, 0, 79), (0, 626, 0, 79)));
    assert_eq!([0, 1, 2].map(|part| lv_rect(&ctx, &mut program, auto, 29, part)), [(43, 602, 86, 625), (56, 602, 72, 606), (43, 608, 86, 625)]);

    // LVS_ALIGNLEFT: down, then across.
    let left = faced(&ctx, small_list(&ctx, &mut program, LVS_ICON | LVS_ALIGNLEFT));
    fill(&mut program, left, 0);
    assert_eq!((list_bars(&ctx, left), client_size(&ctx, left), list_bar(&ctx, left, 0)), (user::WS_HSCROLL, (146, 79), (0, 646, 0, 146)));
    assert_eq!([0, 1, 4, 29].map(|index| lv_rect(&ctx, &mut program, left, index, 1)), [(13, 0, 29, 4), (13, 43, 29, 47), (99, 0, 115, 4), (615, 43, 631, 47)]);
    assert_eq!(lv_rect(&ctx, &mut program, left, 29, 0), (602, 43, 645, 66));
    listview_proc(&ctx, &mut program, left, 0x0114, 1, 0);
    assert_eq!((list_bar(&ctx, left, 0).2, lv_origin(&ctx, &mut program, left), lv_rect(&ctx, &mut program, left, 0, 1)), (21, (21, 0), (-8, 0, 8, 4)), "SB_LINERIGHT");
    listview_proc(&ctx, &mut program, left, 0x1013, 29, 0);
    assert_eq!(list_bar(&ctx, left, 0).2, 645 - 146, "LVM_ENSUREVISIBLE");
    // Down and Right go along a column and to the next.
    let grid = grid_of(&ctx, &mut program, left);
    assert_eq!((grid.key(0x28, Some(0)), grid.key(0x27, Some(0)), grid.key(0x28, Some(1))), (Some(1), Some(2), Some(2)));
}
