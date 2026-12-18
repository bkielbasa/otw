//! A .NET 8 WinForms program's common controls keep W text past the code
//! page (#717): OtwForms (scripts/guests/dotnet/winforms) run with
//! `unicode` shows a ToolStrip, StatusStrip, TreeView, ListView with
//! columns and a custom-format DateTimePicker, and raw status bar,
//! toolbar and rebar controls, all holding "Zażółć 😀 漢字", in a window
//! titled so (#727). It reads every text back through the W messages and
//! reports any that changed. The raw toolbar and rebar are given Segoe
//! UI 14 with WM_SETFONT and measure their labels in it (#750). The rebar
//! draws its bands' colours and bitmap round a flat toolbar in one (#779,
//! #780), in two rows with etched lines between its bands and rows
//! (RBS_BANDBORDERS, #790). A third rebar sends RBN_CHILDSIZE and
//! RBN_AUTOBREAK and draws its chevron hot and pushed (#800). Its own
//! process: the test sets the OTW_* variables the runner reads.
//!
//! The program is built, not kept in the repository (see
//! tests/dotnet_winforms.rs); without it and without a .NET SDK the test
//! says "skipping" and passes.

#[path = "common/stubs.rs"]
mod stubs;
#[path = "common/tooltip.rs"]
mod tooltip;

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const APP: &str = "OtwForms";

/// The published program's folder, built if it is not there and an SDK is.
fn program_folder() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let folder = std::env::var_os("OTW_DOTNET_GUESTS").map(PathBuf::from).unwrap_or_else(|| root.join("target/dotnet")).join(APP);
    if !folder.join(format!("{APP}.exe")).is_file() {
        let built = std::process::Command::new("bash").arg(root.join("scripts/build-dotnet-guests.sh")).status().is_ok_and(|s| s.success());
        if !built || !folder.join(format!("{APP}.exe")).is_file() {
            eprintln!("skipping: {APP} is not built and there is no .NET SDK to build it");
            return None;
        }
    }
    Some(folder)
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// #717: the same program's second form (with "unicode" after the
/// report's name) holds "Zażółć 😀 漢字" in a ToolStrip, a StatusStrip, a
/// TreeView, a details ListView and its column titles, a custom-format
/// date picker, and a raw status bar, toolbar and rebar. What each
/// control's W messages give back is the text given, whole (the report's
/// "wtext NAME same ..."), and the controls draw it with linked fonts:
/// the screenshot is kept with OTW_WINFORMS_SHOTS. Then the pointer
/// rests on the tree, whose WinForms ToolTip (TTF_SUBCLASS | TTF_IDISHWND)
/// shows "Żółw ąę 😀 漢字.txt" below it (#729).
#[test]
#[ignore = "runs a .NET 8 WinForms program (CoreCLR's JIT under the emulator): slow; `make test-real`"]
fn a_winforms_programs_common_controls_keep_unicode_text() {
    let Some(folder) = program_folder() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-dotnet-winforms-unicode-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    copy_folder(&folder, &drive.join(APP));
    // The linked fonts (Droid Sans Fallback, Noto Emoji) where they are:
    // OTW_FONT_DIRS as given, else the repository's fonts folder.
    if std::env::var_os("OTW_FONT_DIRS").is_none() {
        let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
        std::env::set_var("OTW_FONT_DIRS", &fonts);
    }
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_IDLE_EXIT", "120");
    let shot = drive.join("unicode.ppm");
    // #757: the pointer rests on the ToolStrip's button, whose tip
    // WinForms shows after WM_MOUSEHOVER; #729: then on the tree, whose
    // ToolTip shows; #751: then on the raw flat toolbar's first button,
    // which is hot.
    let strip_shot = drive.join("strip-tip.ppm");
    let tip_shot = drive.join("tip.ppm");
    let hot_shot = drive.join("hot.ppm");
    // #791: then the drag rebar's third band is dragged by its label up
    // into the first row, and the first band's label double-clicked.
    let drag_shot = drive.join("drag.ppm");
    // #800: then the pointer rests on the chevron rebar's chevron (hot),
    // presses it (pushed while its popup menu is up), and leaves it.
    let chevron_shots = [drive.join("chevron-hot.ppm"), drive.join("chevron-pushed.ppm"), drive.join("chevron-left.ppm")];
    std::env::set_var(
        "OTW_INPUT",
        format!(
            "f OTW 300; t 4; s {}; {}; {}; {}; {}; {}; k 27; t 30",
            shot.display(),
            tooltip::hover(STRIP_POINT, &strip_shot),
            tooltip::hover(TREE_POINT, &tip_shot),
            tooltip::hover(TOOL_POINT, &hot_shot),
            drag_steps(&drag_shot),
            chevron_steps(&chevron_shots)
        ),
    );
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{APP}\\{APP}.exe");
    let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\" C:\\TEMP\\report.txt unicode").as_bytes(), shared.clone()).unwrap();
    let exit = vm.run().expect("it exits cleanly").exit_code;

    let report = fs::read_to_string(drive.join("TEMP/report.txt")).expect("the program's report");
    if let Some(keep) = std::env::var_os("OTW_WINFORMS_SHOTS") {
        let _ = fs::create_dir_all(&keep);
        let _ = fs::copy(&shot, Path::new(&keep).join("unicode.ppm"));
        let _ = fs::copy(&tip_shot, Path::new(&keep).join("unicode-tip.ppm"));
        let _ = fs::copy(&strip_shot, Path::new(&keep).join("unicode-strip-tip.ppm"));
        let _ = fs::copy(&hot_shot, Path::new(&keep).join("unicode-hot.ppm"));
        let _ = fs::copy(&drag_shot, Path::new(&keep).join("unicode-drag.ppm"));
        for shot in &chevron_shots {
            let _ = fs::copy(shot, Path::new(&keep).join(format!("unicode-{}", shot.file_name().unwrap().to_string_lossy())));
        }
        let _ = fs::write(Path::new(&keep).join("unicode-report.txt"), &report);
    }
    assert!(!report.contains("exception"), "{report}");
    assert_eq!(exit, 0, "{report}");
    let checked: Vec<&str> = report.lines().filter(|l| l.starts_with("wtext ")).collect();
    for name in ["tree0", "tree1", "item0", "item1", "column0", "column1", "header0", "header1", "status0", "status1", "tool0", "tool0info", "tool1", "tool1info", "band", "date"] {
        let line = checked.iter().find(|l| l.split(' ').nth(1) == Some(name)).unwrap_or_else(|| panic!("{name} in {report}"));
        assert_eq!(line.split(' ').nth(2), Some("same"), "{line}\n{report}");
    }
    // The W lengths count UTF-16 units: SB_GETTEXTW's and
    // SB_GETTEXTLENGTHW's, TB_GETBUTTONTEXTW's.
    for line in report.lines().filter(|l| l.starts_with("slength") || l.starts_with("tlength")) {
        let numbers: Vec<&str> = line.split(' ').collect();
        let n = numbers.len();
        assert!(numbers[n - 1] == numbers[n - 2], "{line}");
    }
    // #750: the raw toolbar and rebar keep the font WM_SETFONT gave
    // (WM_GETFONT) and measure their labels in it as GDI does: a list
    // button with no image is 2 edges, the image's place (16), the list
    // gap (4), the widest label and the padding (7) wide, and the image's
    // height or a line's and the padding (6) tall; the band's header is
    // its label and 4 pixels either side, the bar as tall as a line.
    let value = |name: &str| -> Vec<i32> {
        let line = report.lines().find(|l| l.split(' ').next() == Some(name)).unwrap_or_else(|| panic!("{name} in {report}"));
        line.split(' ').skip(1).map(|n| n.parse().unwrap()).collect()
    };
    assert!(report.lines().any(|l| l == "tfont same") && report.lines().any(|l| l == "rfont same"), "{report}");
    let (first, second, size, header) = (value("textent1"), value("textent2"), value("tsize"), value("rheader"));
    assert!(first[1] > 16, "a big font: {first:?}\n{report}");
    assert_eq!(size, [2 * 2 + 16 + 4 + first[0].max(second[0]) + 7, first[1].max(15) + 6], "TB_GETBUTTONSIZE\n{report}");
    assert_eq!(header[0], 4 + first[0] + 4, "cxHeader\n{report}");
    assert!(header[1] >= first[1], "RB_GETBARHEIGHT\n{report}");
    assert!(shot.is_file(), "the screenshot");
    // The tree's ToolTip (TTF_SUBCLASS, #729): its text whole, shown on
    // COLOR_INFOBK below the pointer.
    let shown = tooltip::texts(&shared);
    assert!(shown.iter().any(|t| t == "Żółw ąę 😀 漢字.txt"), "{shown:?}\n{report}");
    let count = tooltip::infobk_below(&tip_shot, TREE_POINT);
    assert!(count > 200, "the tip's background below the pointer ({count} pixels)\n{report}");
    // #757: the ToolStrip button's tip, shown after WM_MOUSEHOVER (a
    // cursor's height below the pointer, as WinForms places it). Before,
    // its hover timer took SPI_GETMOUSEHOVERTIME's 0 and WinForms showed
    // "Value '0' is not a valid value for Interval".
    let count = tooltip::infobk_below(&strip_shot, STRIP_POINT);
    assert!(count > 200, "the ToolStrip button's tip ({count} pixels)\n{report}");
    // #751: the raw flat toolbar's first button is hot under the pointer
    // (the theme's hot look: it changed from before the hover), the
    // second not. Where they are comes from the report (TB_GETITEMRECT on
    // the screen): the font #750 gives them makes them as wide as their
    // labels in it.
    let (button0, button1) = (value("tbutton0"), value("tbutton1"));
    let inside = |r: &[i32], (x, y): (i32, i32)| r[0] <= x && x < r[2] && r[1] <= y && y < r[3];
    assert!(inside(&button0, (TOOL_POINT.0 - 30, TOOL_POINT.1 - 10)) && inside(&button0, (TOOL_POINT.0 + 29, TOOL_POINT.1 + 9)), "the pointer on the first button: {button0:?}\n{report}");
    assert!(button1[0] >= button0[2], "the second beside it: {button1:?}\n{report}");
    let (width, before) = tooltip::ppm_pixels(&fs::read(&shot).unwrap());
    let (_, after) = tooltip::ppm_pixels(&fs::read(&hot_shot).unwrap());
    let changed = |x0: i32, x1: i32, y0: i32, y1: i32| (y0..y1).flat_map(|y| (x0..x1).map(move |x| (y * width + x) as usize)).filter(|&i| before[i] != after[i]).count();
    let first = changed(TOOL_POINT.0 - 30, TOOL_POINT.0 + 30, TOOL_POINT.1 - 10, TOOL_POINT.1 + 10);
    let second = changed(button1[0], button1[2], button1[1], button1[3]);
    assert!(first > 300 && second == 0, "the hot button ({first} pixels changed, {second} beside it)\n{report}");
    // #769: the raw toolbar is transparent (TBSTYLE_TRANSPARENT): its
    // panel's colour (WinForms paints it on WM_PRINTCLIENT) shows beside
    // and under its buttons; its second button is marked (TB_MARKBUTTON,
    // TB_ISBUTTONHIGHLIGHTED): its label on the highlight colour.
    assert!(report.lines().any(|l| l == "tmark 1 1"), "{report}");
    let tools = value("rawtools");
    let colour = |x0: i32, x1: i32, y0: i32, y1: i32, c: u32| (y0..y1).flat_map(|y| (x0..x1).map(move |x| (y * width + x) as usize)).filter(|&i| before[i] == c).count();
    let beside = colour(button1[2] + 10, tools[0] + 600, tools[1] + 2, tools[1] + 44, 0xC8E6FF);
    assert!(beside > 150 * 40, "the panel's colour beside the buttons ({beside} pixels)\n{report}");
    let around = colour(button0[0], button0[2], button0[1], button0[1] + 3, 0xC8E6FF);
    assert!(around > 100, "and round the first button's label ({around} pixels)\n{report}");
    let marked = colour(button1[0], button1[2], button1[1], button1[3], 0x0078D7);
    assert!(marked > 500, "the marked button's label on the highlight ({marked} pixels)\n{report}");
    assert_eq!(colour(button0[0], button0[2], button0[1], button0[3], 0x0078D7), 0, "the first not marked\n{report}");
    // #779, #780: the raw rebar (themed off) draws its bands' colours: the
    // first band's label in the bar's text colour (RB_SETTEXTCOLOR, dark
    // red), the second band in its background colour (RB_SETBKCOLOR,
    // orange) round the flat toolbar it holds, which Windows made
    // transparent; the third tiled with its red and blue bitmap.
    assert!(report.lines().any(|l| l == "rtextold -1") && report.lines().any(|l| l == "tflat 1"), "{report}");
    let (band0, band1, band2, inner) = (value("rband0"), value("rband1"), value("rband2"), value("fbutton"));
    assert_eq!((band0[4], band1[4], band1[5]), (0xC0, 0xC0, 0x0078_C8FF), "the bands' colours\n{report}");
    let red_label = colour(band0[0], band0[2], band0[1], band0[3], 0xC00000);
    assert!(red_label > 20, "the first band's label in the bar's text colour ({red_label} pixels)\n{report}");
    let round = colour(inner[2] + 2, inner[4], inner[1], inner[3], 0xFFC878);
    assert!(round > 15 * (inner[3] - inner[1]) as usize, "the band's colour beside the toolbar's button ({round} pixels)\n{report}");
    let band = colour(band1[0], band1[2], band1[1], band1[3], 0xFFC878);
    assert!(band > 400, "and round the toolbar ({band} pixels)\n{report}");
    let (red, blue) = (colour(band2[0], band2[2], band2[1], band2[3], 0xFF0000), colour(band2[0], band2[2], band2[1], band2[3], 0x0000FF));
    assert!(red > 200 && blue > 200, "the third band's bitmap ({red} red, {blue} blue pixels)\n{report}");
    // #790: the rebar has RBS_BANDBORDERS and RBS_VARHEIGHT, and its
    // fourth band starts a second row (RBBS_BREAK): 2 pixels between the
    // bands and between the rows, an etched line in each (the shadow,
    // then the highlight); the second row its own height.
    let band3 = value("rband3");
    assert!(report.lines().any(|l| l == "rrows 2"), "two rows\n{report}");
    assert_eq!((band1[0] - band0[2], band2[0] - band1[2], band3[1] - band0[3]), (2, 2, 2), "2 pixels between bands and rows\n{report}");
    assert_eq!(band3[0], band0[0], "the second row from the bar's left\n{report}");
    let at = |x: i32, y: i32| before[(y * width + x) as usize];
    let mid = (band0[1] + band0[3]) / 2;
    assert_eq!([at(band1[0] - 2, mid), at(band1[0] - 1, mid)], [0xA0A0A0, 0xFFFFFF], "the line between the first bands\n{report}");
    assert_eq!([at(band2[0] - 2, mid), at(band2[0] - 1, mid)], [0xA0A0A0, 0xFFFFFF], "and the next\n{report}");
    assert_eq!([at(band3[0] + 40, band0[3]), at(band3[2] - 5, band0[3] + 1)], [0xA0A0A0, 0xFFFFFF], "the line below the first row\n{report}");
    assert!(band3[3] - band3[1] < band0[3] - band0[1], "the second row its own height: {band3:?} {band0:?}\n{report}");
    // #791: the drag rebar's third band ("Cc", RBBS_BREAK) on a second
    // row; RB_HITTEST finds the first band's gripper (RBHT_GRABBER) and
    // label (RBHT_CAPTION), the second band's child area (RBHT_CLIENT).
    // Dragged by its label up into the first row: RBN_BEGINDRAG (band
    // 2), RBN_HEIGHTCHANGE (one row now), RBN_LAYOUTCHANGED, RBN_ENDDRAG
    // (its new index); one row of three, its RBBS_BREAK gone. The double
    // click on the first band's label (RBS_DBLCLKTOGGLE): RBN_MINMAX,
    // RBN_LAYOUTCHANGED.
    let lines: Vec<&str> = report.lines().collect();
    assert!(lines.contains(&"dstart rows 2") && lines.contains(&"dend rows 1"), "{report}");
    assert!(lines.contains(&"dstart band 2 0 26 620 50 C 1"), "{report}");
    for line in ["dstart hit 3 10 4 0 0", "dstart hit 12 10 2 0 0", "dstart hit 300 10 3 1 1"] {
        assert!(lines.contains(&line), "{line}\n{report}");
    }
    let notes: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("rbn ")).collect();
    let after = notes.iter().position(|l| *l == "rbn -835 2").unwrap_or_else(|| panic!("RBN_BEGINDRAG\n{report}"));
    let ended = notes.iter().position(|l| l.starts_with("rbn -836 ")).unwrap_or_else(|| panic!("RBN_ENDDRAG\n{report}"));
    assert_eq!(&notes[after..=ended], ["rbn -835 2", "rbn -831", "rbn -833", notes[ended]], "{report}");
    assert_eq!(&notes[ended + 1..], ["rbn -852", "rbn -833"], "the double click\n{report}");
    let moved: Vec<Vec<&str>> = lines.iter().filter_map(|l| l.strip_prefix("dend band ")).map(|l| l.split(' ').collect()).collect();
    assert!(moved.len() == 3 && moved.iter().all(|b| b[2] == "0" && b[6] == "0"), "one row, no breaks: {moved:?}\n{report}");
    let mut ids: Vec<&str> = moved.iter().map(|b| b[5]).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["A", "B", "C"], "{report}");
    // #800: the chevron rebar tells its parent RBN_CHILDSIZE for its
    // button, which the parent makes 150 wide; RBN_AUTOBREAK (uMsg
    // RB_INSERTBANDW) before its second band goes to a row of its own,
    // and before its third, which the parent refuses: two rows, the
    // third beside the second.
    for line in ["cbn -853 1 B 1034 0 1", "cbn -853 2 Z 1034 0 1", "crows 2", "chit 613 13 8 0"] {
        assert!(lines.contains(&line), "{line}\n{report}");
    }
    assert!(lines.iter().any(|l| l.starts_with("cbn -839 0 S ")), "RBN_CHILDSIZE\n{report}");
    let child: Vec<i32> = lines.iter().find_map(|l| l.strip_prefix("cchild ")).unwrap_or_else(|| panic!("{report}")).split(' ').map(|v| v.parse().unwrap()).collect();
    assert_eq!(child[2] - child[0], 150, "the button as wide as the parent said\n{report}");
    let band = |n: usize| -> Vec<i32> { lines.iter().find_map(|l| l.strip_prefix(&format!("cband {n} "))).unwrap_or_else(|| panic!("{report}")).split(' ').map(|v| v.parse().unwrap()).collect() };
    assert_eq!(band(2)[1], band(1)[1], "the refused break: the third beside the second\n{report}");
    assert!(band(1)[1] > band(0)[3], "the second on a row of its own\n{report}");
    // Its chevron: hot (a raised edge) under the pointer, pushed (a
    // sunken one) while RBN_CHEVRONPUSHED's popup menu is up, flat once
    // the pointer left.
    let rect: Vec<i32> = lines.iter().find_map(|l| l.strip_prefix("cbn -841 0 ")).unwrap_or_else(|| panic!("RBN_CHEVRONPUSHED\n{report}")).split(' ').map(|v| v.parse().unwrap()).collect();
    assert!(lines.contains(&"cmenu 0"), "the menu closed\n{report}");
    let (x, y) = CHEVRON_BAR;
    let corners = |shot: &Path| {
        let (width, pixels) = tooltip::ppm_pixels(&fs::read(shot).unwrap());
        let at = |px: i32, py: i32| pixels[(py * width + px) as usize] & 0xFF_FFFF;
        (at(x + rect[0], y + rect[1]), at(x + rect[2] - 1, y + rect[3] - 1))
    };
    assert_eq!(corners(&chevron_shots[0]), (0xFFFFFF, 0xA0A0A0), "hot\n{report}");
    assert_eq!(corners(&chevron_shots[1]), (0xA0A0A0, 0xFFFFFF), "pushed\n{report}");
    let (top_left, bottom_right) = corners(&chevron_shots[2]);
    assert!(top_left != 0xFFFFFF && bottom_right != 0xA0A0A0 && top_left == bottom_right, "flat after: {top_left:06x} {bottom_right:06x}\n{report}");
}

/// The chevron rebar's client origin on the screen (its panel at (10,
/// 522) in the form's client area).
const CHEVRON_BAR: (i32, i32) = (54, 584);

/// #800: script steps that rest the pointer on the chevron rebar's
/// chevron (5 pixels from the right of its first band's 620, 12 down),
/// press it, keep the screen while its popup menu is up, close the menu
/// (Escape), let go, move off onto the band's button and keep the
/// screen after each.
fn chevron_steps(shots: &[PathBuf; 3]) -> String {
    let (x, y) = CHEVRON_BAR;
    let (cx, cy) = (x + 613, y + 12);
    format!(
        "m {cx} {cy}; t 1; s {}; d; t 1; s {}; k 27; t 1; u; m {} {cy}; t 1; s {}",
        shots[0].display(),
        shots[1].display(),
        x + 300,
        shots[2].display()
    )
}

/// The drag rebar's client origin on the screen (its panel at (54, 342),
/// the bar 140 below its top).
const DRAG_BAR: (i32, i32) = (54, 482);

/// #791: script steps that press on the drag rebar's third band's label
/// (its second row), drag it up and right into the first row past the
/// second band, let go, double-click the first band's label and keep
/// the screen in `shot`.
fn drag_steps(shot: &Path) -> String {
    let (x, y) = DRAG_BAR;
    format!(
        "m {} {}; t 1; d; m {} {}; m {} {}; m {} {}; m {} {}; t 1; u; t 1; m {} {}; d; u; d; u; t 1; s {}",
        x + 14, y + 38, x + 18, y + 34, x + 150, y + 22, x + 300, y + 12, x + 400, y + 10, x + 14, y + 12, shot.display()
    )
}

/// Where the pointer rests on the ToolStrip's button (the strip along the
/// top of the form's client area, at (44, 62)).
const STRIP_POINT: (i32, i32) = (80, 74);

/// Where the pointer rests on the raw toolbar's first button (its panel
/// at (54, 342) on the screen, the toolbar at its top; the test checks
/// the button's rectangle in the report holds it).
const TOOL_POINT: (i32, i32) = (94, 354);

/// Where the pointer rests on the tree (the screen point; the form at
/// (40, 40), the tree at (10, 40) in its client area, 200 x 120).
const TREE_POINT: (i32, i32) = (150, 180);
