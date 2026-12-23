//! Where an HDS_FILTERBAR header's filter row is and how it is drawn,
//! replayed from Windows (#1288).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::Rect;

const GEOMETRY_V5: &str = include_str!("../../testdata/hd1288-windows.txt");
const GEOMETRY_V6: &str = include_str!("../../testdata/hd1288v6-windows.txt");
const PICTURES_V5: &str = include_str!("../../testdata/hd1288b-windows.txt");
const PICTURES_V6: &str = include_str!("../../testdata/hd1288bv6-windows.txt");

/// The probe's two items: Name 100, Size 120.
const WIDTHS: [i32; 2] = [100, 120];

/// "a b c d" as numbers.
fn numbers(text: &str) -> Vec<i32> {
    text.split([' ', ',']).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap()).collect()
}

fn rect_of(text: &str) -> Rect {
    let n = numbers(text);
    Rect::new(n[0], n[1], n[2], n[3])
}

/// A header as the probe makes one: 300 wide, `h` high, `style`, the
/// two items, its theme taken off for `off`, in `font` ("none" or
/// "Face -height").
fn probe_header(ctx: &ApiContext, program: &mut Program, style: u32, h: i32, off: bool, font: &str) -> u32 {
    use crate::win32::header::*;
    use crate::win32::nt6::testing::wide;
    let params = user::CreateParams { class: "SysHeader32".into(), style: 0x5000_0000 | style, parent: PARENT, width: 300, height: 30, ..Default::default() };
    let header = user::create_window(ctx, program, params);
    assert_ne!(header, 0);
    if off {
        ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(header);
    }
    if font != "none" {
        let (face, height) = font.rsplit_once(' ').unwrap();
        send(ctx, program, header, 0x0030, font_handle(ctx, face, height.parse().unwrap()), 1);
    }
    let (item, text) = (0x7_1000, 0x7_1200);
    let hditem = crate::win32::x64::View::new(program, &HDITEM, item);
    for (index, (title, width)) in [("Name", WIDTHS[0]), ("Size", WIDTHS[1])].into_iter().enumerate() {
        program.write_bytes(text, &wide(title)).unwrap();
        for (field, set) in [(0, HDI_TEXT | HDI_WIDTH | HDI_FORMAT), (1, width as u32), (2, text), (5, 0x4000)] {
            hditem.set(program, field, set);
        }
        assert_eq!(send(ctx, program, header, HDM_INSERTITEMW, index as u32, item), index as u32);
    }
    user::set_window_pos(ctx, program, header, 0, 0, 0, 300, h, 0x4 | 0x10);
    program.take();
    header
}

/// HDM_HITTEST from `from` to `to` down column `fixed` (`col`) or along
/// row `fixed`, as the probe prints it: runs " y0-y1 flags item".
fn hit_runs(ctx: &ApiContext, program: &mut Program, header: u32, col: bool, from: i32, to: i32, fixed: i32) -> String {
    let info = 0x7_6000;
    let mut runs: Vec<(i32, i32, u32, i32)> = Vec::new();
    for v in from..=to {
        let (x, y) = if col { (fixed, v) } else { (v, fixed) };
        let _ = program.write_u32(info, x as u32);
        let _ = program.write_u32(info + 4, y as u32);
        send(ctx, program, header, 0x1206, 0, info);
        let (flags, item) = (program.read_u32(info + 8).unwrap(), program.read_u32(info + 12).unwrap() as i32);
        match runs.last_mut() {
            Some(run) if run.2 == flags && run.3 == item => run.1 = v,
            _ => runs.push((v, v, flags, item)),
        }
    }
    runs.iter().map(|(a, b, f, i)| format!(" {a}-{b} {f:x} {i}")).collect()
}

/// One case of round hd1288: its title line and the lines under it.
struct Case<'a> {
    title: &'a str,
    lines: Vec<&'a str>,
}

impl<'a> Case<'a> {
    fn all(oracle: &'a str, head: &str) -> Vec<Case<'a>> {
        let mut cases: Vec<Case> = Vec::new();
        for line in oracle.lines() {
            if line.starts_with(head) && line.contains(": ") {
                cases.push(Case { title: line, lines: Vec::new() });
            } else if line.starts_with("  ") {
                if let Some(case) = cases.last_mut() {
                    case.lines.push(line);
                }
            }
        }
        cases
    }

    /// What follows `key` on the line that starts with it.
    fn after(&self, key: &str) -> &'a str {
        let line = self.lines.iter().find(|l| l.starts_with(key)).unwrap_or_else(|| panic!("{key} in {}", self.title));
        &line[key.len()..]
    }

    fn style(&self) -> u32 {
        use crate::win32::header::*;
        if self.title.contains("HDS_BUTTONS|HDS_FILTERBAR") {
            HDS_BUTTONS | HDS_FILTERBAR
        } else if self.title.contains("HDS_FILTERBAR") {
            HDS_FILTERBAR
        } else {
            HDS_BUTTONS
        }
    }

    fn font(&self) -> &'a str {
        let rest = self.title.split_once(' ').unwrap().1;
        rest.split(", ").next().unwrap()
    }

    fn off(&self) -> bool {
        self.title.contains("theme off")
    }

    /// The client's height: "... client 300 x 45 ...".
    fn height(&self) -> i32 {
        numbers(self.title.split(" x ").nth(1).unwrap().split(' ').next().unwrap())[0]
    }
}

/// #1288: every case of `scripts/windows-oracle/lv1066.c` round hd1288
/// (run 51021001453, Windows Server 2025 and 2022 the same but for
/// ClearType's colours; `testdata/hd1288-windows.txt` version 5,
/// `hd1288v6-windows.txt` version 6 as made, themed off and Explorer's;
/// six fonts, no images and 16, HDS_FILTERBAR with and without
/// HDS_BUTTONS and HDS_BUTTONS alone, in a window HDM_LAYOUT's height
/// high, 16 more and 8 less). Windows' own lines follow the rules
/// first: the filter row from [`filter_top`] (half the height less a
/// pixel: the themed titles' 24 do not count), HDM_GETITEMRECT the
/// whole height, HDM_EDITFILTER's Edit at [`filter_edit_rect`] of the
/// cell left of the button, HDN_FILTERBTNCLICK's button 17 wide from the
/// row's top to the bottom. Then OTW's header in each case answers the
/// same: HDM_HITTEST down two columns and along the filter row (a
/// divider is grabbed right of it there, its button reaching the
/// item's right), the item rectangles, the Edit (and its style) and the
/// button's notification.
#[test]
fn the_filter_row_is_where_windows_puts_it() {
    use crate::win32::header::*;
    let mut checked = 0;
    for (oracle, v6) in [(GEOMETRY_V5, false), (GEOMETRY_V6, true)] {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
        let program = &mut program;
        for case in Case::all(oracle, "hd1288 ") {
            if case.title.starts_with("hd1288 font") {
                continue;
            }
            let what = format!("version 6 {v6}: {}", case.title);
            let h = case.height();
            let style = case.style();
            let filter = style & HDS_FILTERBAR != 0;
            // Windows' lines by the rules.
            let rects: Vec<Rect> = [Rect::new(0, 0, 100, h), Rect::new(100, 0, 220, h)].to_vec();
            assert_eq!(case.after("  items "), format!("{} {} {} {}, {} {} {} {}", 0, 0, 100, h, 100, 0, 220, h), "{what}");
            let col50 = case.after("  hit col 50:");
            if filter {
                let top = filter_top(h);
                assert!(col50.contains(&format!(" {top}-{} 10 0", h - 1)), "{what}: the filters from {top}: {col50}");
                for index in 0..2 {
                    let (cell, button) = filter_cells(rects[index], top, h);
                    let edit = rect_of(case.after(&format!("  edit {index}: answer 1, edit 1 at ")).split(" style").next().unwrap());
                    assert_eq!(edit, filter_edit_rect(cell), "{what}: edit {index}");
                    assert_eq!(button.width(), FILTER_BUTTON);
                    if index == 0 {
                        let rc = rect_of(case.after("  button at ").split("rc ").nth(1).unwrap().split(" item").next().unwrap());
                        assert_eq!(rc, button, "{what}: the button");
                    }
                }
            }
            // OTW's header in the same case.
            let header = probe_header(&ctx, program, style, h, case.off(), "none");
            for (index, rect) in rects.iter().enumerate() {
                send(&ctx, program, header, HDM_GETITEMRECT, index as u32, 0x7_5000);
                assert_eq!(crate::win32::gdi::read_rect(program, 0x7_5000).unwrap(), *rect, "{what}: item {index}");
            }
            assert_eq!(hit_runs(&ctx, program, header, true, -1, h, 50), col50, "{what}: column 50");
            assert_eq!(hit_runs(&ctx, program, header, true, -1, h, 92), case.after("  hit col 92:"), "{what}: column 92");
            let row = case.after(&format!("  hit row {}:", h - 3));
            assert_eq!(hit_runs(&ctx, program, header, false, -1, 300, h - 3), row, "{what}: row {}", h - 3);
            if filter {
                for index in 0..2u32 {
                    let line = case.after(&format!("  edit {index}: answer 1, edit 1 at "));
                    assert_eq!(send(&ctx, program, header, HDM_EDITFILTER, index, 0), 1, "{what}");
                    let edit = with_header(&ctx, header, |hd| hd.filter_edit).expect("an edit").hwnd;
                    let w = ctx.shared.borrow().gui.window(edit).cloned().unwrap();
                    let theirs = rect_of(line.split(" style").next().unwrap());
                    assert_eq!(Rect::new(w.x, w.y, w.x + w.width, w.y + w.height), theirs, "{what}: OTW's edit {index}");
                    assert_eq!(format!("{:x}", w.style | if w.visible { 0x1000_0000 } else { 0 }), line.split("style ").nth(1).unwrap().split(' ').next().unwrap(), "{what}: its style");
                    end_filter_edit(&ctx, program, header, false);
                }
                program.take();
                let bx: i32 = numbers(case.after("  button at ").split(':').next().unwrap())[0];
                let rc = case.after("  button at ").split("rc ").nth(1).unwrap().split(" item").next().unwrap();
                send(&ctx, program, header, 0x0201, 0, at(bx, h - 3));
                send(&ctx, program, header, 0x0202, 0, at(bx, h - 3));
                let seen = program.take();
                assert_eq!(seen.first(), Some(&Seen(N_FILTERBTNCLICK, 0, rect_of(rc).left, Some(rc.to_string()))), "{what}: the button's click");
            }
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().visible = false;
            checked += 1;
        }
    }
    // Version 5 has no theme (its three were the same to the byte; one
    // kept): 6 fonts x 2 image lists x 3 styles x 3 heights; version 6
    // three times that.
    assert_eq!(checked, 108 + 324);
}

/// Pixels of a round-2 case: row y's runs "x0-x1 rrggbb", by row.
fn windows_rows(case: &Case) -> std::collections::BTreeMap<i32, Vec<u32>> {
    let mut rows = std::collections::BTreeMap::new();
    for line in &case.lines {
        let Some(rest) = line.strip_prefix("  px row ") else { continue };
        let (y, runs) = rest.split_once(':').unwrap();
        let mut row = vec![0; 300];
        for run in runs.split_whitespace().collect::<Vec<_>>().chunks(2) {
            let (a, b) = run[0].split_once('-').unwrap();
            let colour = u32::from_str_radix(run[1], 16).unwrap();
            for x in a.parse::<usize>().unwrap()..=b.parse::<usize>().unwrap() {
                row[x] = colour;
            }
        }
        rows.insert(y.parse().unwrap(), row);
    }
    rows
}

/// #1288: the pictures of `lv1066.c` round hd1288 b (run 51021918013,
/// `testdata/hd1288b-windows.txt` version 5, `hd1288bv6-windows.txt`
/// version 6; the system font, Segoe UI 9 and Arial -20, each theme,
/// HDS_FILTERBAR with and without HDS_BUTTONS, the filters empty and item
/// 0's "abc"; from 2 rows over the filter row to the bottom). OTW's
/// header in each case draws the filter row as Windows does to the
/// pixel under the items: each cell on the button face (version 5 the
/// window's colour) over a black bottom line, its button raised 17 wide
/// from the row's top to the bottom. What is OTW's own and counted, not
/// compared: the text slots ([`filter_text_slot`]: Windows' grey "type
/// here" words in an empty filter and its fonts' letters), the funnel
/// inside the button's edges, the titles above the row and the space
/// right of the items (OTW's flat look and theme).
#[test]
fn the_filter_row_is_drawn_as_on_windows() {
    use crate::win32::header::*;
    let (mut cases, mut compared) = (0, 0);
    let mut own = [0usize; 4];
    let mut wrong: Vec<String> = Vec::new();
    for (oracle, v6) in [(PICTURES_V5, false), (PICTURES_V6, true)] {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
        let program = &mut program;
        for case in Case::all(oracle, "hd1288b ") {
            if case.title.starts_with("hd1288b colours") {
                continue;
            }
            let what = format!("version 6 {v6}: {}", case.title);
            let h = case.height();
            let top = filter_top(h);
            let header = probe_header(&ctx, program, case.style(), h, case.off(), case.font());
            if case.title.contains("item 0 abc") {
                with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISSTRING, text: units("abc"), ..Filter::default() });
            }
            header_proc(&ctx, program, header, 0x000F, 0, 0);
            // Windows' line height in the case's font (lv1278's metrics).
            let theirs_line = match case.font() {
                "none" => 16,
                "Segoe UI -12" => 15,
                _ => 23,
            };
            let ours_line = ListFont::of(&ctx, header).text_height();
            let rows = windows_rows(&case);
            for (&y, row) in &rows {
                for (x, &colour) in row.iter().enumerate() {
                    let x = x as i32;
                    let item = (0..2).find(|&i| x >= [0, 100][i] && x < [100, 220][i]);
                    let part = match item {
                        None => 3,
                        Some(_) if y < top => 2,
                        Some(i) => {
                            let full = Rect::new([0, 100][i], 0, [100, 220][i], h);
                            let (cell, button) = filter_cells(full, top, h);
                            let slots = [filter_text_slot(cell, theirs_line), filter_text_slot(cell, ours_line)];
                            let glyph = Rect::new(button.left + 2, button.top + 2, button.right - 2, button.bottom - 2);
                            if slots.iter().any(|s| s.contains(x, y)) {
                                0
                            } else if glyph.contains(x, y) {
                                1
                            } else {
                                4
                            }
                        }
                    };
                    let ours = list_pixel(&ctx, header, x, y) & 0xFF_FFFF;
                    if part == 4 {
                        if ours != colour && wrong.len() < 30 {
                            wrong.push(format!("{what}: ({x}, {y}) OTW {ours:06x} Windows {colour:06x}"));
                        }
                        compared += 1;
                    } else if ours != colour {
                        own[part] += 1;
                    }
                }
            }
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().visible = false;
            cases += 1;
        }
    }
    assert_eq!(cases, 12 + 36);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // (Pixels compared, every one Windows'; then those OTW draws its own
    // way, a known count: in the text slots (Windows' grey words in an
    // empty filter, its fonts' letters), the funnel, the titles' last two
    // rows (OTW's flat look and theme parts), right of the items. Fewer
    // in the text slots since OTW's fonts measure as Windows', #1377;
    // more again since their letters are kerned as Windows', #1420: the
    // stand-ins' other letters at Windows' places; more since Segoe UI's
    // are ClearType's and fitted, #1766, their colours Windows' own
    // subpixels but OTW's letters; more since the other stand-ins' are
    // ClearType's too, #1775.)
    assert_eq!((compared, own), (86960, [48682, 5568, 15864, 29110]));
}

/// Columns of the row y (in the cell 0..`to`) whose pixel is `colour`.
fn columns_of(ctx: &ApiContext, header: u32, y0: i32, y1: i32, to: i32, colour: u32) -> Vec<i32> {
    (0..to).filter(|&x| (y0..y1).any(|y| list_pixel(ctx, header, x, y) & 0xFF_FFFF == colour)).collect()
}

/// #1357: an empty filter cell shows OTW's own prompt in COLOR_GRAYTEXT,
/// 6 in from the cell's left (Windows shows words of its own there;
/// OTW's differ by design, so only the place and colours are Windows'):
/// version 6 puts the window's colour behind it as wide as the words and
/// no further than the Edit's right; a set filter shows its own text and
/// no prompt, an empty string the prompt; a narrow column clips it; the
/// open Edit hides it.
#[test]
fn an_empty_filter_cell_shows_the_prompt() {
    use crate::win32::gdi::sys_color;
    use crate::win32::header::*;
    for v6 in [false, true] {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
        let program = &mut program;
        let h = 44;
        let top = filter_top(h);
        let header = probe_header(&ctx, program, HDS_FILTERBAR, h, false, "none");
        let (grey, window, face) = (sys_color(17) & 0xFF_FFFF, sys_color(5) & 0xFF_FFFF, sys_color(15) & 0xFF_FFFF);
        let paint = |program: &mut Program| {
            header_proc(&ctx, program, header, 0x000F, 0, 0);
        };
        // Empty: grey from 6, within the Edit's right (the button's left less 6).
        paint(program);
        let grey_x = columns_of(&ctx, header, top, h, 100, grey);
        let (first, last) = (*grey_x.first().expect("prompt drawn"), *grey_x.last().unwrap());
        assert!(first >= 6 && first <= 8, "v6 {v6}: starts at {first}");
        assert!(last < 100 - FILTER_BUTTON - 6 + 1, "v6 {v6}: ends at {last}");
        // Version 6: the window's colour behind the words, as wide as them.
        let behind = columns_of(&ctx, header, top + 1, h - 2, 100 - FILTER_BUTTON, window);
        if v6 {
            assert_eq!((behind.first().copied(), behind.last().copied()), (Some(6), Some(6 + behind.len() as i32 - 1)), "contiguous from 6");
            assert!(*behind.last().unwrap() <= 100 - FILTER_BUTTON - 6, "never past the Edit's right");
            assert!(behind.len() >= grey_x.len());
            assert_eq!(list_pixel(&ctx, header, 6 + behind.len() as i32 + 1, top + 5) & 0xFF_FFFF, face);
        }
        // An empty string shows it too.
        with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISSTRING, ..Filter::default() });
        paint(program);
        assert_eq!(columns_of(&ctx, header, top, h, 100, grey), grey_x, "empty string");
        // A set filter: its text in the text colour, no grey.
        with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISSTRING, text: units("abc"), ..Filter::default() });
        paint(program);
        assert!(columns_of(&ctx, header, top, h, 100 - FILTER_BUTTON, grey).is_empty(), "v6 {v6}: no prompt over a filter");
        assert!(!columns_of(&ctx, header, top, h, 100 - FILTER_BUTTON, sys_color(8) & 0xFF_FFFF).is_empty());
        // The other cell is still empty and shows it, from its left + 6.
        let second: Vec<i32> = (100..220).filter(|&x| (top..h).any(|y| list_pixel(&ctx, header, x, y) & 0xFF_FFFF == grey)).collect();
        assert!(second[0] >= 106 && second[0] <= 108, "{second:?}");
        // A narrow column clips it at the Edit's right.
        with_header(&ctx, header, |hd| hd.items[0].filter = Filter::default());
        with_header(&ctx, header, |hd| hd.items[0].width = 40);
        paint(program);
        let narrow = columns_of(&ctx, header, top, h, 40, grey);
        assert!(narrow.iter().all(|&x| x <= 40 - FILTER_BUTTON - 6), "v6 {v6}: {narrow:?}");
        with_header(&ctx, header, |hd| hd.items[0].width = 100);
        // The open Edit hides it.
        paint(program);
        assert_eq!(send(&ctx, program, header, HDM_EDITFILTER, 0, 0), 1);
        paint(program);
        assert!(columns_of(&ctx, header, top, h, 100, grey).is_empty(), "v6 {v6}: Edit open");
    }
}
