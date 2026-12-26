//! A .NET 8 WinForms program (OtwForms, scripts/guests/dotnet/winforms)
//! on the runner: CoreCLR's JIT, System.Drawing over GDI+, and the
//! controls WinForms makes of Windows' own (#171). Its window shows a
//! picture read back from PNG in a PictureBox, an ImageList's squares in
//! a ListView (small icons), an owner-drawn ListBox, a panel painted in
//! OnPaint (a gradient, a path, text) and a button counting its clicks;
//! Escape closes it. `ApplicationConfiguration.Initialize` turns visual
//! styles on (an activation context of the comctl32 6 manifest), so the
//! button draws itself through OTW's built-in theme (#480). The program writes where its controls are and what
//! happened to a report file; the test checks the screen there. A
//! TreeView's rows and a ComboBox's drop-down list follow their Segoe UI
//! font (#533, #546): the test opens the list and looks at it too.
//!
//! The program is self-contained (it carries Microsoft's .NET runtime),
//! so it is built, not kept in the repository: scripts/build-dotnet-guests.sh
//! puts it in target/dotnet (or name the folder with OTW_DOTNET_GUESTS).
//! Without it and without a .NET SDK to build it, the test says
//! "skipping" and passes.

#[path = "common/test_dir.rs"]
mod test_dir;

#[path = "common/stubs.rs"]
mod stubs;

use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const APP: &str = "OtwForms";

/// A path the code page cannot say, on the program's command line (#726).
const UNICODE_ARGUMENT: &str = "C:\\TEMP\\Zażółć 漢字 😀";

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

/// A PPM screenshot: its width and its pixels (0xRRGGBB).
fn read_ppm(path: &Path) -> (usize, Vec<u32>) {
    let bytes = fs::read(path).expect("the screenshot");
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..at]).into_owned());
    }
    let width: usize = fields[1].parse().unwrap();
    let pixels = bytes[at + 1..].chunks_exact(3).map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
    (width, pixels)
}

/// Where the form's window is on the screen (its Location,
/// StartPosition.Manual).
const FORM_AT: (i32, i32) = (40, 40);

/// Where the script clicks the details view's first label and the
/// full-row list's first row, down the form's client area.
const LABEL_CLICK_Y: i32 = 410;
const FULLROW_CLICK_Y: i32 = 420;

/// The form's client area on the screen: inside its sizing frame, under
/// its caption, whatever those measure (#883: the caption grew from 18 to
/// 23 and every number written for the screen was 5 off).
fn form_client() -> (i32, i32) {
    use otw_vm::win32::user::{nc_insets_for, WS_CAPTION, WS_THICKFRAME};
    let (left, top, ..) = nc_insets_for(WS_CAPTION | WS_THICKFRAME, 0, false);
    (FORM_AT.0 + left, FORM_AT.1 + top)
}

/// What a selected row of a list with the focus is drawn on
/// (COLOR_HIGHLIGHT): the script waits for it after its clicks.
const HIGHLIGHT: u32 = 0x0078D4;

/// An input script whose `m x y`, `p x y ...` and `c x y ...` steps are
/// written in the form's client area, as the runner wants it: on the
/// screen. (Its other steps, and an `m #id x y`, are as they were.)
fn on_screen(script: &str, (left, top): (i32, i32)) -> String {
    let steps: Vec<String> = script
        .split(';')
        .map(|step| {
            let words: Vec<&str> = step.split_whitespace().collect();
            match words[..] {
                ["m", x, y] => format!("m {} {}", x.parse::<i32>().expect("m x y") + left, y.parse::<i32>().expect("m x y") + top),
                [wait @ ("p" | "c"), x, y, ref rest @ ..] => {
                    format!("{wait} {} {} {}", x.parse::<i32>().expect("x") + left, y.parse::<i32>().expect("y") + top, rest.join(" "))
                }
                _ => step.trim().to_string(),
            }
        })
        .collect();
    steps.join("; ")
}

#[test]
#[ignore = "runs a .NET 8 WinForms program (CoreCLR's JIT under the emulator): slow; `make test-real`"]
fn a_winforms_program_shows_images_owner_drawn_controls_and_takes_clicks() {
    let Some(folder) = program_folder() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = test_dir::TestDir::new("dotnet-winforms");
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    copy_folder(&folder, &drive.join(APP));
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_IDLE_EXIT", "120");
    let shot = drive.join("shot.ppm");
    let selected_shot = drive.join("selected.ppm");
    let list_shot = drive.join("list.ppm");
    let header_shot = drive.join("header.ppm");
    let edit_shot = drive.join("edit.ppm");
    let order_shot = drive.join("order.ppm");
    let fullrow_shot = drive.join("fullrow.ppm");
    let date_shot = drive.join("date.ppm");
    let month_shot = drive.join("month.ppm");
    let updown_shot = drive.join("updown.ppm");
    let sort_shot = drive.join("sort.ppm");
    let tree_shot = drive.join("tree.ppm");
    // The form at (40, 40) (StartPosition.Manual). Every place below and
    // every `m` of the script is in the form's client area, as the
    // program lays its controls out (a control's client area is its
    // Location and its border, 2); `on_screen` and `form` add where that
    // is on the screen, which follows the frame's metrics (#883).
    // The button at (10, 240), 100 x 30, the ListView's first item at
    // (92, 12). Two clicks on the button, the first screenshot (the
    // squares unselected), one click on the first item and a screenshot
    // of it selected. Then a click on the ComboBox at (250, 470) opens its list,
    // a second screenshot, a press outside the list (on the label) closes
    // it and goes no further (#861: the list is a window with the mouse,
    // and Escape is the form's, which closes on it: KeyPreview). The
    // first screenshot waits for the form's red, lime and blue
    // (the picture, the list's squares, the swatches, the panel's star)
    // to be drawn, not a fixed time (#476). A screenshot checked
    // for what a click did waits for something only its result shows, never for a colour
    // already there or a time (#2294: a busy host's program handles the
    // click before the screenshot or after it): the highlight behind the
    // selected item, the open list's highlighted item, the label's edit
    // (its border), the reordered rows, the highlighted full row, the
    // calendar's border, the accent round the edit with the focus.
    // Then the details view's header (#534; the list's client area at
    // (12, 382), its first column 120 wide): a click on the second
    // column's title, its first divider dragged 30 to the right, a
    // screenshot; and its first item's label edited (#532): a click
    // selects it, a second one a second later opens the edit, "Abc" and
    // Enter. Then the reordered list's first title (#605; its client
    // area at (492, 12)) dragged right past its last one's middle, a
    // screenshot. Then the full-row-select list's first row (#620; its
    // client area at (492, 392)) clicked in its last column, a
    // screenshot. Then the date picker (#626; its client area at (732,
    // 12), 146 wide): its drop-down button, a screenshot of the calendar
    // under it, a click on a day in its fourth week. The time picker's
    // up-down's upper arrow, then its check box. The raw up-down (#635;
    // at (792, 260), 16 x 24, beside its edit): its upper
    // arrow twice, its lower once, a screenshot. The month calendar (its
    // client area at (730, 80)) clicked at (113, 100) in it, a
    // screenshot, Right. Escape closes the form. Before the month
    // calendar, the sortable list's titles (#712; its client area at
    // (732, 422)): "Name" twice, "Size" once, a screenshot; then the
    // sorted tree's second row (#724; its client area at (252, 502), rows
    // 18 high), a screenshot. Last, before Escape (#741, #743): the
    // small icons' first item clicked, Shift+End, and the first item
    // dragged 25 to the right.
    let origin = form_client();
    let form = |x: i32, y: i32| (origin.0 + x, origin.1 + y);
    // (The `p` steps wait for a colour in a part of the form's client
    // area, the `c` steps for a part to differ from the last screenshot:
    // the reordered list's rows, and the sortable list's, sorted before
    // its title is clicked again, so that is no double click.)
    let accent = otw_vm::win32::theme::accent();
    let script = format!(
        "f OTW 300; t 2; m 60 255; d; u; t 1; m 60 255; d; u; t 1; \
         p 0 0 492 299 FF0000 1500 300; p 0 0 492 299 00FF00 2000 300; p 0 0 492 299 0000FF 1500 300; s {}; \
         m 106 18; d; u; p 92 12 136 18 {HIGHLIGHT:06X} 200 300; s {}; \
         m 336 480; d; u; p 250 484 190 60 {HIGHLIGHT:06X} 2500 300; s {}; m 256 255; d; u; t 1; \
         m 152 388; d; u; t 1; m 131 388; d; m 141 388; m 161 388; u; t 1; s {}; \
         m 22 {LABEL_CLICK_Y}; d; u; p 12 400 120 20 {HIGHLIGHT:06X} 200 300; t 1; d; u; p 12 400 120 20 646464 100 300; s {}; k 65 A; k 66 b; k 67 c; k 13; t 2; \
         m 522 20; d; m 532 20; m 606 20; m 682 20; u; c 492 34 200 40 1000 300; s {}; \
         m 672 {FULLROW_CLICK_Y}; d; u; p 492 412 210 16 {HIGHLIGHT:06X} 1500 300; s {}; \
         m 870 21; d; u; p 732 38 150 150 646464 200 300; s {}; m 843 133; d; u; t 2; m 870 46; d; u; t 1; m 740 51; d; u; t 1; \
         m 802 268; d; u; t 1; m 802 268; d; u; t 1; m 802 280; d; u; t 1; p 730 260 80 1 {accent:06X} 80 300; s {}; \
         m 772 430; d; u; c 732 442 200 56 1000 300; t 2; m 772 430; d; u; t 2; m 892 430; d; u; t 2; s {}; \
         m 286 529; d; u; t 2; s {}; \
         m 843 180; d; u; t 2; s {}; k 39; t 1; \
         m 106 18; d; u; t 1; kd 16; k 35; ku 16; t 1; m 106 18; d; m 112 18; m 131 24; t 1; u; t 1; k 27; t 30",
        shot.display(),
        selected_shot.display(),
        list_shot.display(),
        header_shot.display(),
        edit_shot.display(),
        order_shot.display(),
        fullrow_shot.display(),
        date_shot.display(),
        updown_shot.display(),
        sort_shot.display(),
        tree_shot.display(),
        month_shot.display()
    );
    let script = on_screen(&script, origin);
    std::env::set_var("OTW_INPUT", &script);
    // A step out of time ends the script (#745): the program idles out
    // and the checks fail at once, not after every later step's wait.
    std::env::set_var("OTW_INPUT_FAIL_FAST", "1");
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{APP}\\{APP}.exe");
    // (#726: its second argument a path named in Polish, Japanese and an
    // emoji, which it gets whole.)
    let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\" C:\\TEMP\\report.txt \"{UNICODE_ARGUMENT}\"").as_bytes(), shared).unwrap();
    let exit = vm.run().expect("it exits cleanly").exit_code;

    let report = fs::read_to_string(drive.join("TEMP/report.txt")).expect("the program's report");
    // The screenshots kept to look at, with OTW_WINFORMS_SHOTS naming a
    // folder.
    if let Some(keep) = std::env::var_os("OTW_WINFORMS_SHOTS") {
        let _ = fs::create_dir_all(&keep);
        for file in [&shot, &selected_shot, &list_shot, &header_shot, &edit_shot, &order_shot, &fullrow_shot, &date_shot, &month_shot, &updown_shot, &sort_shot, &tree_shot] {
            let _ = fs::copy(file, Path::new(&keep).join(file.file_name().unwrap()));
        }
        let _ = fs::write(Path::new(&keep).join("report.txt"), &report);
    }
    assert!(!report.contains("exception"), "{report}");
    assert_eq!(exit, 0, "{report}");
    let lines: Vec<&str> = report.lines().collect();
    for expected in ["started", "shown", "click 1", "click 2", "closed"] {
        assert!(lines.contains(&expected), "{expected:?} in {report}");
    }
    // #741, #743: the small icons' list, its first item clicked, Shift+End
    // and the first item dragged: ItemDrag with the selection kept. Its
    // cells are 112 wide, so in its 136 pixels its items go one to a row,
    // and Shift+End selects all three (#1058; Windows, lv1058.c: so in
    // comctl32 version 5 and 6, and version 6 selects the items between
    // the mark and the end in any layout). (A program built before this
    // has no such line.)
    if report.contains("itemdrag") {
        assert!(lines.contains(&"itemdrag One Left 3"), "{report}");
    }
    // #706: System.IO makes, lists, moves, copies and reads back files
    // named in Polish, Japanese and an emoji, and they are on the disk by
    // those names. (A program built before this has no "unifile" line.)
    if let Some(line) = lines.iter().find_map(|line| line.strip_prefix("unifile ")) {
        assert_eq!(line, "gęślą jaźń 😀.txt Zażółć gęślą jaźń False kopia ę.txt|Żółw.txt", "{report}");
        let folder = drive.join("TEMP/Zażółć 漢字");
        assert_eq!(fs::read_to_string(folder.join("Żółw.txt")).unwrap(), "Zażółć gęślą jaźń");
        assert!(folder.join("kopia ę.txt").is_file());
    }
    // #726, #728: the path on its command line reaches it whole (Main's
    // args, Environment.GetCommandLineArgs, Environment.CommandLine), and
    // the registry gives back what it set whole. (A program built before
    // this has no such lines.)
    if let Some(line) = lines.iter().find_map(|line| line.strip_prefix("uniargs ")) {
        assert_eq!(line, format!("{UNICODE_ARGUMENT}|{UNICODE_ARGUMENT}|whole"), "{report}");
    }
    if let Some(line) = lines.iter().find_map(|line| line.strip_prefix("uniregistry ")) {
        assert_eq!(line, format!("{UNICODE_ARGUMENT}|Żółw,漢字,😀|Żółw 漢字"), "{report}");
    }
    // Where each control is on the screen: (x, y, width, height).
    let places: HashMap<&str, [i32; 4]> = lines
        .iter()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let name = parts.next()?;
            let numbers: Vec<i32> = parts.map(|p| p.parse().ok()).collect::<Option<_>>()?;
            Some((name, numbers.try_into().ok()?))
        })
        .collect();

    // The form's client area is where its frame and caption put it: what
    // the script's clicks and the places below are worked out from.
    assert_eq!((places["form"][0], places["form"][1]), origin, "the form's client area on the screen: {report}");

    let (width, pixels) = read_ppm(&shot);
    let at = |x: i32, y: i32| pixels[y as usize * width + x as usize];
    let near = |what: &str, x: i32, y: i32, want: u32, tolerance: i32| {
        let got = at(x, y);
        let ok = (0..3).all(|i| ((got >> (8 * i) & 0xFF) as i32 - (want >> (8 * i) & 0xFF) as i32).abs() <= tolerance);
        assert!(ok, "{what}: ({x}, {y}) is {got:06x}, not {want:06x}");
    };
    // The PictureBox: the four quadrants of the picture read back from PNG.
    let [px, py, ..] = places["picture"];
    near("picture", px + 8, py + 8, 0xFF0000, 0);
    near("picture", px + 40, py + 8, 0x00FF00, 0);
    near("picture", px + 8, py + 40, 0x0000FF, 0);
    near("picture", px + 40, py + 40, 0xFFFFFF, 0);
    // The ListView: the ImageList's red, lime and blue squares beside the
    // items, no column header above them. Its items go one to a row
    // (cells of 112 in 136, #1058): the squares one under another at its
    // left, red first.
    let [lx, ly, lw, lh] = places["list"];
    let square_row = |colour: u32| (ly..ly + lh).find(|&y| (lx..lx + lw).filter(|&x| at(x, y) == colour).count() >= 12);
    let rows = [0xFF0000, 0x00FF00, 0x0000FF].map(|colour| square_row(colour).unwrap_or_else(|| panic!("the list has a {colour:06x} square")));
    assert!(rows[0] < ly + 6 && rows[0] + 12 <= rows[1] && rows[1] + 12 <= rows[2], "the squares one to a row, red at the top: {rows:?}");
    for (y, colour) in rows.into_iter().zip([0xFF0000, 0x00FF00, 0x0000FF]) {
        assert_eq!(at(lx + 1, y + 1), colour, "the {colour:06x} square at the list's left");
    }
    // Its first item clicked: selected, its square blended with the
    // highlight (half of each), the others' as they were.
    {
        let (width, pixels) = read_ppm(&selected_shot);
        let at = |y: i32| pixels[(y + 1) as usize * width + (lx + 1) as usize];
        let blended = (0..3).all(|i| ((at(rows[0]) >> (8 * i) & 0xFF) as i32 - ((0xFF0000 >> (8 * i) & 0xFF) + (HIGHLIGHT >> (8 * i) & 0xFF)) as i32 / 2).abs() <= 2);
        assert!(blended, "the selected item's square is {:06x}, not red blended with the highlight", at(rows[0]));
        assert_eq!((at(rows[1]), at(rows[2])), (0x00FF00, 0x0000FF), "the other items' squares");
    }
    // The owner-drawn ListBox: each item's swatch, drawn by the program.
    let [cx, cy, ..] = places["colours"];
    near("Red swatch", cx + 10, cy + 10, 0xFF0000, 0);
    near("Green swatch", cx + 10, cy + 30, 0x00FF00, 0);
    near("Blue swatch", cx + 10, cy + 50, 0x0000FF, 0);
    // The panel's OnPaint: a red-to-blue gradient across its top half, a
    // lime star and black text below.
    let [nx, ny, nw, nh] = places["panel"];
    near("gradient's left", nx + 1, ny + 10, 0xFF0000, 8);
    near("gradient's right", nx + nw - 2, ny + 10, 0x0000FF, 8);
    near("gradient's middle", nx + nw / 2, ny + 10, 0x7F007F, 12);
    near("star", nx + nh / 2 + 4, ny + nh * 3 / 4, 0x00FF00, 0);
    let ink = (ny + nh / 2..ny + nh).flat_map(|y| (nx + nh..nx + nh + 80).map(move |x| (x, y))).filter(|&(x, y)| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x60)).count();
    assert!(ink > 100, "{ink} dark pixels of \"OTW\"");
    // The button, themed (#480): the theme's light face (normal, under
    // the pointer or pressed) inside a one-pixel outline (grey, or the
    // accent), not the classic button face.
    use otw_vm::win32::{theme, uxtheme::look};
    let [bx, by, bw, bh] = places["button"];
    let face = at(bx + 4, by + bh / 2);
    assert!([look::FACE, look::FACE_HOT, look::FACE_PRESSED].contains(&face), "the button's face is {face:06x}");
    let outline = at(bx + bw / 2, by);
    assert!([look::LINE, theme::accent(), theme::accent_strong()].contains(&outline), "the button's outline is {outline:06x}");
    // #493: WinForms' default font is the system's message font
    // (SystemFonts.MessageBoxFont), Segoe UI 9 as on Windows 10, so every
    // control has it. (A program built before this line was added has none.)
    if let Some(font) = lines.iter().find_map(|line| line.strip_prefix("font ")) {
        assert_eq!(font, "Segoe UI, Segoe UI, Segoe UI 9", "{report}");
    }
    // #481: the TextBox and the TabControl, in Segoe UI (TrueType,
    // Selawik standing in): the text box puts each character (EM_POSFROMCHAR)
    // where GDI measures the text before it (GetTextExtentPoint32, through
    // TextRenderer), and draws it there; each tab is its label's measured
    // width and the same padding, its label drawn inside it. (A program
    // built before these controls were added has none to check.)
    if let (Some(&[bx, by, _, bh]), Some(&[tx, ty, ..])) = (places.get("box"), places.get("tabs")) {
        let row = |name: &str| places.get(name).copied();
        let chars: Vec<[i32; 4]> = (0..).map_while(|i| row(&format!("char{i}"))).collect();
        assert_eq!(chars.len(), "Wil mm".len() + 1, "{report}");
        let (x0, y0) = (chars[0][0], chars[0][1]);
        assert!(x0 >= 0 && y0 >= 0, "{report}");
        for (i, c) in chars.iter().enumerate().take(chars.len() - 1) {
            assert_eq!((c[0] - x0, c[1]), (c[2], y0), "character {i} where its text is measured: {report}");
        }
        let width = chars[chars.len() - 1][2];
        let dark = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x80);
        let ink: Vec<i32> = (bx..bx + 130).filter(|&x| (by..by + bh).any(|y| dark(x, y))).collect();
        assert!(!ink.is_empty(), "the text box's text is drawn");
        let (first, last) = (ink[0] - bx, ink[ink.len() - 1] - bx);
        assert!(first >= x0 - 1 && last <= x0 + width && last - first >= width - 4, "the text drawn at {first}..{last}, measured {x0}..{}: {report}", x0 + width);
        let tabs: Vec<[i32; 4]> = (0..).map_while(|i| row(&format!("tab{i}"))).collect();
        assert_eq!(tabs.len(), 3, "{report}");
        // A tab is its label's width and the padding, but no narrower than
        // six of its font's average characters and the padding (#968;
        // Windows, tabs968.c): "i" is wider than its label and the padding.
        let padding = tabs[0][1] - tabs[0][2];
        for (i, t) in tabs.iter().enumerate() {
            if i < 2 {
                assert_eq!(t[1] - t[2], padding, "tab {i} is its label's width and the padding: {report}");
            } else {
                assert!(t[1] > t[2] + padding && t[1] < tabs[0][1], "tab {i}, \"i\", is the least width a tab has: {report}");
            }
            let label = (tx + t[0]..tx + t[0] + t[1]).flat_map(|x| (ty..ty + 20).map(move |y| (x, y))).filter(|&(x, y)| dark(x, y)).count();
            assert!(label > 3, "tab {i}'s label is drawn in it ({label} dark pixels)");
        }
    }
    // #677: Polish text and an emoji in the form's title, a Label, a
    // Button, a ListBox's items and a ComboBox's come back whole through
    // GetWindowTextW, LB_GETTEXT and CB_GETLBTEXT; the list box draws its
    // first item, and the combo box its field, as wide as GDI measures the
    // text in their font (the emoji perhaps in colour, not dark), not as
    // wide as the code page's '?'s. (A program built before these were
    // added has none.)
    let unicode: Vec<&str> = lines.iter().filter_map(|line| line.strip_prefix("wtext ")).collect();
    if !unicode.is_empty() {
        assert_eq!(unicode.len(), 7, "{report}");
        for line in &unicode {
            assert!(line.split(' ').nth(1) == Some("same"), "{line}: {report}");
        }
        assert!(unicode.contains(&"form same OTW WinForms Zażółć gęślą jaźń 😀"), "{report}");
        assert!(unicode.contains(&"ulist1 same Żółw i gęś"), "{report}");
        let measured = |name: &str| {
            lines.iter().find_map(|line| {
                let numbers: Vec<i32> = line.strip_prefix(name)?.strip_prefix(' ')?.split(' ').map(|p| p.parse().ok()).collect::<Option<_>>()?;
                <[i32; 7]>::try_from(numbers).ok()
            })
        };
        let dark = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x80);
        for (name, left) in [("ulist", 2), ("ucombo", 4)] {
            let [x, y, w, h, whole, plain, questions] = measured(name).unwrap_or_else(|| panic!("{name}: {report}"));
            let rows = if name == "ulist" { y..y + 16 } else { y + 3..y + h - 3 };
            let end = (x + left..x + w - 20).rev().find(|&cx| rows.clone().any(|cy| dark(cx, cy))).unwrap_or(0) - x - left;
            assert!((plain - 4..=whole).contains(&end), "{name}: its text ends {end} pixels in; measured {plain} (without the emoji), {whole} (with it), {questions} as '?'s: {report}");
        }
    }
    // #525: the list views in Segoe UI measure and draw with it. The
    // small icons' labels are their text's measured width and the same
    // margin; the details view's rows are as high as the text at least
    // and follow each other; LVM_GETSTRINGWIDTH is GDI's width; the
    // autosized column is its widest text and Windows' 12; a hit test in
    // the second row's second column finds them; and no text is drawn
    // past the last column (the long one is cut with an ellipsis).
    if let Some(&[dx, dy, dw, dh]) = places.get("details") {
        let row = |name: &str| places.get(name).copied();
        let items: Vec<[i32; 4]> = (0..).map_while(|i| row(&format!("item{i}"))).collect();
        assert_eq!(items.len(), 3, "{report}");
        for item in &items {
            assert_eq!(item[2] - item[3], items[0][2] - items[0][3], "a label is its text's width and a margin: {report}");
        }
        let rows: Vec<[i32; 4]> = (0..).map_while(|i| row(&format!("drow{i}"))).collect();
        assert_eq!(rows.len(), 2, "{report}");
        assert!(rows[0][1] >= rows[0][3], "a row is as high as its text: {report}");
        assert_eq!(rows[1][0] - rows[0][0], rows[0][1], "rows follow each other: {report}");
        for i in 0..2 {
            let [lvm, gdi, ..] = row(&format!("strw{i}")).expect("LVM_GETSTRINGWIDTH");
            assert_eq!(lvm, gdi, "LVM_GETSTRINGWIDTH {i}: {report}");
        }
        let [c0, c1, c2, widest] = row("cols").expect("the columns");
        assert_eq!(c1, widest + 12, "the autosized column: {report}");
        assert_eq!(row("hit").map(|h| (h[0], h[1])), Some((1, 1)), "{report}");
        let dark = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x80);
        let body = dy + rows[0][0]..(dy + rows[1][0] + rows[1][1]).min(dy + dh);
        let past = (dx + c0 + c1 + c2..dx + dw).filter(|&x| body.clone().any(|y| dark(x, y))).count();
        assert_eq!(past, 0, "no text past the last column: {report}");
        // (Inked: smoothed text is as light as Windows' levels make it,
        // a pixel half covered 178 (#966), so the label's columns are
        // counted by pixels darker than 0xC0.)
        let inked = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0xC0);
        let label = (dx..dx + c0).filter(|&x| (dy + rows[0][0]..dy + rows[0][0] + rows[0][1]).any(|y| inked(x, y))).count() as i32;
        assert!(label >= rows[0][2] / 2, "the first row's label is drawn ({label} inked columns): {report}");
    }
    // #533: the tree's rows are as high as Windows makes them for its
    // font (its cell, 3 more, rounded down to even), each node's
    // rectangle (TVM_GETITEMRECT) one row under the last, and a hit test
    // in the third finds it. #546: the combo's list's rows are the
    // font's cell (CB_GETITEMHEIGHT); open, the list highlights the
    // chosen first item for a row of that height and draws the second.
    if let Some(&[tree_height, combo_height, cell, _]) = places.get("heights") {
        assert_eq!(tree_height, (cell + 3) & !1, "the tree's rows: {report}");
        assert_eq!(combo_height, cell, "the combo's list's rows: {report}");
        let nodes: Vec<[i32; 4]> = (0..).map_while(|i| places.get(format!("node{i}").as_str()).copied()).collect();
        assert_eq!(nodes.len(), 4, "{report}");
        for (i, node) in nodes.iter().enumerate() {
            assert_eq!((node[1], node[3]), (i as i32 * tree_height, tree_height), "node {i}: {report}");
        }
        assert_eq!(places.get("thit").map(|h| h[0]), Some(2), "{report}");
        let [tx, ty, ..] = places["tree"];
        // (Pixels darker than 0xC0, as the details view's label above.)
        let inked = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0xC0);
        for (i, node) in nodes.iter().enumerate() {
            let ink = (tx + node[0]..tx + node[0] + node[2]).filter(|&x| (ty + node[1]..ty + node[1] + node[3]).any(|y| inked(x, y))).count();
            assert!(ink as i32 >= node[2] / 3, "node {i}'s label is drawn in its row ({ink} inked columns): {report}");
        }
        // #734: ShowLines, ShowRootLines (TVS_HASLINES, TVS_LINESATROOT):
        // the top nodes' column runs dotted through Fruit's children's
        // rows down to Vegetables, as Windows draws it: COLOR_GRAYTEXT on
        // every other pixel. The column is at client x 12: the indent's
        // middle, 9, and the 3 that comctl32 version 6 (the program has
        // visual styles on) leaves free left of every row; version 5 has
        // it at 9 (#2305: scripts/windows-oracle/tv2305b.c, "winforms",
        // this tree; rows 18 to 54 of otw-win32-comctl's
        // testdata/tv2305bv6-windows.txt are "WWWWWWWWWWWWGWWW" and all
        // "W" in turn, tv2305b-windows.txt's "WWWWWWWWWGWWW").
        for y in tree_height..3 * tree_height {
            let expected = if y % 2 == 0 { 0x6D6D6D } else { 0xFFFFFF };
            assert_eq!(at(tx + 12, ty + y), expected, "the tree's line at client y {y}: {report}");
        }
        let (list_width, list_pixels) = read_ppm(&list_shot);
        let at = |x: i32, y: i32| list_pixels[y as usize * list_width + x as usize];
        let [cx, cy, ..] = places["combo"];
        let column = cx + 180;
        // (The list is a window with a WS_BORDER frame: COLOR_WINDOWFRAME, #861.)
        let top = (cy + 10..cy + 60).find(|&y| at(column, y) == 0x646464).expect("the list's frame under the combo");
        let highlight = at(column, top + 1);
        assert_ne!(highlight, 0xFFFFFF, "the first item is highlighted");
        let run = (top + 1..).take_while(|&y| at(column, y) == highlight).count() as i32;
        assert_eq!(run, combo_height, "the highlighted row is one row high");
        let ink = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0xA0);
        let second = (cx..cx + 170).filter(|&x| (top + 1 + combo_height..top + 1 + 2 * combo_height).any(|y| ink(x, y))).count();
        assert!(second >= 10, "the second item is drawn in its row ({second} inked columns)");
    }
    // #557: the combo (not CBS_SORT) keeps its items in the order they
    // were added, and has chosen the first, which its list highlights.
    // #558: its WS_VSCROLL is its list's: no scroll bar beside its field,
    // whose client area is its whole width (no strip right of it).
    if let Some(&[wil, second, third, chosen]) = places.get("citems") {
        assert_eq!([wil, second, third, chosen], [0, 1, 2, 0], "the combo's list: {report}");
        let [width, client_width, ..] = places["cwidth"];
        assert!(width - client_width < 10, "no scroll bar beside the combo's field: {report}");
        let [cx, cy, cw, _] = places["combo"];
        let strip = (cx + cw..cx + cw + 8).filter(|&x| (cy + 2..cy + 18).any(|y| at(x, y) >> 16 & 0xFF < 0x90)).count();
        assert_eq!(strip, 0, "nothing dark right of the combo's field");
    }
    // #534: the details view has a SysHeader32 of its own over its
    // columns (LVM_GETHEADER, HDM_GETITEMCOUNT), as wide as the list's
    // client area; a click on the second title is a ColumnClick on it
    // (LVN_COLUMNCLICK); dragging the first divider 30 to the right makes
    // that column 150 (ColumnWidthChanged, from HDN_ITEMCHANGED). #532: a
    // slow second click on the first label edits it (BeforeLabelEdit,
    // LVN_BEGINLABELEDIT); "Abc" and Enter end it with that text
    // (AfterLabelEdit, LVN_ENDLABELEDIT), which the item keeps.
    if let Some(&[hx, hy, hw, hh]) = places.get("header") {
        let [dx, dy, dw, _] = places["details"];
        assert_eq!((dx, dy), form(12, 382), "the script clicks the details view there: {report}");
        assert_eq!((hx, hy, hw), (dx, dy, dw), "the header over the list's columns: {report}");
        assert!((12..=30).contains(&hh), "the header's height {hh}: {report}");
        let [row_y, row_h, ..] = places["drow0"];
        let click = origin.1 + LABEL_CLICK_Y - dy;
        assert!(row_y <= click && click < row_y + row_h, "the script clicks the first row's label: {report}");
        assert_eq!(places.get("hcount").map(|c| c[0]), Some(3), "{report}");
        assert!(lines.contains(&"colclick 1 0 0 0"), "{report}");
        let widths: Vec<&&str> = lines.iter().filter(|l| l.starts_with("colwidth 0 ")).collect();
        assert_eq!(widths.last().map(|l| l.as_ref()), Some("colwidth 0 150 0 0"), "{report}");
        assert!(lines.contains(&"beginedit 0 0 0 0"), "{report}");
        assert!(lines.contains(&"relabel 0 Abc"), "{report}");
        assert!(lines.contains(&"final Abc"), "{report}");
        // The header drawn: its titles' text in the first column's.
        let (width, pixels) = read_ppm(&header_shot);
        let at = |x: i32, y: i32| pixels[y as usize * width + x as usize];
        let dark = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x80);
        let ink = (dx..dx + 150).filter(|&x| (hy..hy + hh).any(|y| dark(x, y))).count();
        assert!(ink > 10, "the header's first title is drawn ({ink} inked columns)");
    }
    // #605, #606: in the reordered list, sizes sit against their
    // column's right and kinds in its middle (LVCFMT_RIGHT, _CENTER); its
    // first title dragged past the last one's middle moves that column
    // last (ColumnReordered from HDN_ENDDRAG: display index 0 to 2), the
    // others' display indices and LVM_GETCOLUMNORDERARRAY follow, and the
    // rows are drawn in the new order. #607: the OwnerDraw list's second
    // title is the program's (DrawColumnHeader, the header's
    // NM_CUSTOMDRAW), magenta; the first is the header's own.
    if let Some(&[ox, oy, ..]) = places.get("ordered") {
        assert_eq!((ox, oy), form(492, 12), "the script drags the reordered list's titles there: {report}");
        for expected in ["reorder 0 2 0 0", "corder 2 0 1 0", "oarray 1 2 0 0"] {
            assert!(lines.contains(&expected), "{expected:?} in {report}");
        }
        let [row_y, row_h, ..] = places["orow"];
        // The inked columns of the first row between x0 and x1 (the
        // list's), in a screenshot.
        let inked = |file: &Path, x0: i32, x1: i32| -> Vec<i32> {
            let (width, pixels) = read_ppm(file);
            let dark = |x: i32, y: i32| (0..3).all(|i| pixels[y as usize * width + x as usize] >> (8 * i) & 0xFF < 0x80);
            (x0..x1).filter(|&x| (oy + row_y..oy + row_y + row_h).any(|y| dark(ox + x, y))).collect()
        };
        // In order: Name 0..70, Size 70..130 (right), Kind 130..200 (centre).
        let size = inked(&shot, 70, 130);
        assert!(size.first().is_some_and(|&x| x > 70 + 12) && size.last().is_some_and(|&x| (130 - 10..=130 - 5).contains(&x)), "\"12 KB\" against its column's right: {size:?}");
        let kind = inked(&shot, 130, 200);
        let middle = (kind.first().unwrap() + kind.last().unwrap()) / 2;
        assert!((165 - 4..=165 + 4).contains(&middle), "\"Text\" in its column's middle: {kind:?}");
        // Moved: Size 0..60, Kind 60..130, Name 130..200.
        let size = inked(&order_shot, 0, 60);
        assert!(size.last().is_some_and(|&x| (60 - 10..=60 - 5).contains(&x)), "the sizes first, still right-aligned: {size:?}");
        let name = inked(&order_shot, 130, 200);
        assert!(name.first().is_some_and(|&x| x <= 130 + 8), "the names last: {name:?}");
        assert!(inked(&order_shot, 60, 130).len() > 10, "the kinds between");
    }
    if let Some(&[x, y, w, h]) = places.get("hdrawn") {
        let [dx, dy, ..] = places["drawn"];
        assert_eq!((x, y, w), (100, 0, 100), "the second title's rectangle: {report}");
        near("the program's title", dx + x + w - 6, dy + y + h / 2, 0xFF00FF, 0);
        let plain = at(dx + 50, dy + y + 3);
        assert_ne!(plain, 0xFF00FF, "the first title is the header's");
    }
    // #609: the OwnerDraw list's cells are asked of the program one by
    // one (DrawSubItem, the list's NM_CUSTOMDRAW with CDDS_SUBITEM), each
    // in its column; the second column is the program's (lime, the list
    // drawing nothing there), the others the list's own (its text).
    if let Some(&[px, py, ..]) = places.get("painted") {
        let [x1, y1, w1, h1] = places["cell1"];
        assert_eq!((x1, w1, places["cell2"][0], places["cell0"][2]), (70, 70, 140, 70), "the cells: {report}");
        for row in [0, 1] {
            near("the program's cell", px + x1 + w1 - 6, py + y1 + row * h1 + h1 / 2, 0x00FF00, 0);
        }
        let ink = (px + 2..px + 68).flat_map(|x| (py + y1..py + y1 + h1).map(move |y| (x, y))).filter(|&(x, y)| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x80)).count();
        assert!(ink > 10, "the list draws the first cell's text ({ink} dark pixels)");
        assert_ne!(at(px + 140 + 64, py + y1 + 2), 0x00FF00, "and the third");
    }
    // #609: the coloured list's first row is yellow with red text
    // (clrTextBk, clrText each cell), the second plain but for its cyan
    // second cell.
    if let Some(&[cx, cy, ..]) = places.get("coloured") {
        let [row_y, row_h, ..] = places["crow"];
        for x in [60, 70 + 64, 140 + 64] {
            near("the yellow row", cx + x, cy + row_y + 2, 0xFFFF00, 0);
        }
        let red = (cx + 2..cx + 68).flat_map(|x| (cy + row_y..cy + row_y + row_h).map(move |y| (x, y))).filter(|&(x, y)| { let p = at(x, y); p >> 16 > 0xC0 && p >> 8 & 0xFF < 0x60 && p & 0xFF < 0x60 }).count();
        assert!(red > 10, "its text red ({red} pixels)");
        near("the cyan cell", cx + 70 + 64, cy + row_y + row_h + 2, 0x00FFFF, 0);
        assert_ne!(at(cx + 140 + 64, cy + row_y + row_h + 2), 0x00FFFF, "only that one");
        assert_ne!(at(cx + 60, cy + row_y + row_h + 2), 0xFFFF00, "the row's own colours again");
    }
    // #620: the full-row-select list's first row, clicked in its last
    // column, is selected (a hit anywhere on the row) and highlighted
    // across every column, in one colour, behind white text; the second
    // row is not.
    if let Some(&[fx, fy, ..]) = places.get("fullrow") {
        assert_eq!((fx, fy), form(492, 392), "the script clicks the full-row list there: {report}");
        let [row_y, row_h, ..] = places["frow"];
        let click = origin.1 + FULLROW_CLICK_Y - fy;
        assert!(row_y <= click && click < row_y + row_h, "the script clicks its first row: {report}");
        assert!(lines.contains(&"fselected 0"), "{report}");
        let (width, pixels) = read_ppm(&fullrow_shot);
        let at = |x: i32, y: i32| pixels[y as usize * width + x as usize];
        let y = fy + row_y + 2;
        let highlight = at(fx + 66, y);
        assert_ne!(highlight, 0xFFFFFF, "the label's cell highlighted");
        for x in [70 + 4, 70 + 64, 140 + 4, 140 + 64] {
            assert_eq!(at(fx + x, y), highlight, "the row highlighted at {x}");
        }
        assert_ne!(at(fx + 140 + 64, y + row_h), highlight, "not the second row");
        // (Its TrueType text is smoothed: light, not only white.)
        let white = (fx + 72..fx + 208).flat_map(|x| (fy + row_y..fy + row_y + row_h).map(move |y| (x, y))).filter(|&(x, y)| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF > 0xC0)).count();
        assert!(white > 10, "the subitems' text in the highlight's text colour ({white} pixels)");
    }
    // #626: the date picker shows its date (DTM_SETSYSTEMTIME) and drops
    // its month calendar down (DTN_DROPDOWN); a day clicked there is its
    // value (DTN_DATETIMECHANGE) and the calendar closes (DTN_CLOSEUP).
    // The time picker's up-down steps its hour (11 PM up: 12 PM) and its
    // check box unchecks it. The month calendar's click picks the day
    // under it (MCM_HITTEST says which): DateChanged and DateSelected;
    // Right moves it a day.
    if let Some(&[dx, dy, dw, _]) = places.get("date") {
        assert_eq!(((dx, dy), dw), (form(732, 12), 146), "the script clicks the date picker there: {report}");
        assert_eq!(places.get("month").map(|m| (m[0], m[1])), Some(form(730, 80)), "and the month calendar there: {report}");
        assert!(lines.contains(&"dtext 2026-12-17 23:05:00 2026-12-17 2026-12-17"), "{report}");
        let date_lines: Vec<&&str> = lines.iter().filter(|l| l.starts_with("ddrop") || l.starts_with("dclose") || l.starts_with("dvalue")).collect();
        assert_eq!(date_lines.len(), 3, "{report}");
        assert_eq!((*date_lines[0], *date_lines[2]), ("ddrop", "dclose"), "{report}");
        assert!(date_lines[1].starts_with("dvalue 2026-12-") && *date_lines[1] != "dvalue 2026-12-17", "a December day: {report}");
        let times: Vec<&&str> = lines.iter().filter(|l| l.starts_with("tvalue ")).collect();
        assert_eq!(times, [&"tvalue 12:05:00 1", &"tvalue 12:05:00 0"], "{report}");
        let hit = lines.iter().find_map(|l| l.strip_prefix("mhit ")).expect("the month calendar's hit test");
        let day = hit.split(' ').next().unwrap();
        assert!(day.starts_with("2026-12-"), "{report}");
        assert!(lines.contains(&format!("mselect {day} {day}").as_str()), "{report}");
        let next: u32 = day[8..].parse::<u32>().unwrap() + 1;
        assert!(lines.contains(&format!("mchange 2026-12-{next:02} 2026-12-{next:02}").as_str()), "Right: {report}");
    }
    // #635: the raw up-down took the EDIT made before it as its buddy
    // (UDS_AUTOBUDDY) and sits at its right over its border, the edit 16
    // narrower (UDS_ALIGNRIGHT) and the up-down 18 wide, to the edit's old
    // right edge (#859: Windows' is 72..90 beside an edit made 10..90,
    // run 50366315121 of the windows-oracle); each arrow asks the form (UDN_DELTAPOS:
    // the value, the step), shows the value in the edit
    // (UDS_SETBUDDYINT) and tells the form (WM_VSCROLL SB_THUMBPOSITION,
    // then SB_ENDSCROLL at the release).
    let (ex, ey) = form(730, 260);
    let (ux, uy) = form(792, 260);
    assert_eq!(places.get("udedit"), Some(&[ex, ey, 64, 24]), "{report}");
    assert_eq!(places.get("updown"), Some(&[ux, uy, 18, 24]), "the script clicks the up-down there: {report}");
    let steps: Vec<&&str> = lines.iter().filter(|l| l.starts_with("uddelta ") || l.starts_with("udscroll ")).collect();
    assert_eq!(
        steps,
        [&"uddelta 5 1", &"udscroll 4 6", &"udscroll 8 6", &"uddelta 6 1", &"udscroll 4 7", &"udscroll 8 7", &"uddelta 7 -1", &"udscroll 4 6", &"udscroll 8 6"],
        "{report}"
    );
    assert!(lines.contains(&"udfinal 6 6"), "{report}");
    // #712: Sorting = Ascending (LVS_SORTASCENDING) keeps the items in
    // Windows' order of their texts; a click on a title sorts the other
    // list by WinForms' ListViewItemSorter (LVM_SORTITEMS calling back
    // into the program): by name up, down, then by size; the selected
    // row (gamma) stays selected wherever it goes.
    assert_eq!(places.get("sortable").map(|p| (p[0], p[1])), Some(form(732, 422)), "the script clicks the sortable list there: {report}");
    for expected in [
        "sortedlist 0 apple Apple banana pear",
        "lvsort 0 0: Alpha beta gamma selected gamma 2",
        "lvsort 0 1: gamma beta Alpha selected gamma 0",
        "lvsort 1 0: beta gamma Alpha selected gamma 1",
    ] {
        assert!(lines.contains(&expected), "{expected:?} in {report}");
    }
    // #724: Sorted = true and a TreeViewNodeSorter: the tree views keep
    // the nodes in the order WinForms gave them (the program's invariant
    // globalization compares ordinally: "Apple" before "apple"; by
    // length), nodes added later included; the selection stays on
    // banana; a click on the second row selects the node drawn there
    // (WinForms hears TVN_SELCHANGEDW).
    assert_eq!(places.get("sortedtree").map(|p| (p[0], p[1])), Some(form(252, 502)), "the script clicks the sorted tree there: {report}");
    for expected in [
        "tvsorted 0 Apple apple banana pear",
        "tvsorter a bb ccc dddd",
        "tvsorted 0 Apple apple banana cherry pear",
        "tvsorter a bb ee ccc dddd",
        "tvcaret banana 18",
        "tvselect Apple",
        // #746: the sorter tree's BackColor and ForeColor as WinForms
        // gave them (TVM_SETBKCOLOR, TVM_SETTEXTCOLOR), returned by
        // TVM_GETBKCOLOR and TVM_GETTEXTCOLOR (COLORREFs).
        "tvcolors 4202512 65535",
    ] {
        assert!(lines.contains(&expected), "{expected:?} in {report}");
    }
    // #746: the sorter tree drawn in them: dark blue behind its rows,
    // its labels in yellow, nothing in black. #754: its first node
    // selected, but it never had the focus (HideSelection): nothing grey
    // behind it. #759: its five rows overflow it, and its ClientSize
    // (220 x 75 less a 2-pixel border) leaves its scroll bar out at once
    // (Form.Shown measures it before any paint).
    {
        let (width, pixels) = read_ppm(&tree_shot);
        let at = |x: i32, y: i32| pixels[y as usize * width + x as usize];
        let [sx, sy, sw, sh] = places["sortertree"];
        // (The bar is 17 wide, as Windows' is: #859.)
        assert_eq!((sw, sh), (216 - 17, 71), "the sorter tree's ClientSize: {report}");
        assert_eq!((at(sx + sw - 4, sy + sh - 4), at(sx + sw / 2, sy + 4)), (0x102040, 0x102040), "the sorter tree's background: {report}");
        let area = || (sx..sx + sw).flat_map(|x| (sy..sy + sh).map(move |y| (x, y)));
        // (The text smoothed: yellow is red and green high, blue low. Over
        // the dark blue, as light as Windows' smoothing levels make the
        // edges (#966), red and green past 0x80 count.)
        let yellow = area().filter(|&(x, y)| at(x, y) >> 16 > 0x80 && at(x, y) >> 8 & 0xFF > 0x80 && at(x, y) & 0xFF < 0x60).count();
        let black = area().filter(|&(x, y)| at(x, y) == 0).count();
        assert!(yellow > 40 && black == 0, "the sorter tree's labels in yellow ({yellow} yellow, {black} black pixels): {report}");
        let grey = area().filter(|&(x, y)| at(x, y) == 0xF0F0F0).count();
        assert_eq!(grey, 0, "the sorter tree's selection hidden: {report}");
    }
    let (width, pixels) = read_ppm(&updown_shot);
    let at = |x: i32, y: i32| pixels[y as usize * width + x as usize];
    // The arrows: a dark glyph in each half.
    for (top, bottom) in [(uy + 2, uy + 12), (uy + 12, uy + 22)] {
        let dark = (ux + 2..ux + 14).flat_map(|x| (top..bottom).map(move |y| (x, y))).filter(|&(x, y)| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x60)).count();
        assert!(dark >= 3, "an arrow in {top}..{bottom}: {dark} dark pixels");
    }
    // #645: the edit has the focus after the clicks; the border drawn round
    // the up-down is the edit's own, in the colour it has now (the
    // accent, as the edit's left side and top), not a grey of its own.
    let edge = at(ex, ey + 12);
    assert_eq!((at(ux + 17, ey + 12), at(ux + 8, uy), at(ux + 8, uy + 23)), (edge, edge, edge), "the up-down wears the edit's border: {edge:06x}");
    assert_eq!(at(ex + 26, ey), edge, "the edit's top");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
