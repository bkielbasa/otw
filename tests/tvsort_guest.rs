//! Tree views that sort their items (#724), in the headless runner:
//! `TVSORT.EXE` and `TVSORT32.EXE` (scripts/guests/tvsort.c, built by
//! scripts/build-tvsort-guest.sh) sort a tree's children by their texts
//! (TVM_SORTCHILDREN: lstrcmpiW, the children only, fRecurse or not),
//! insert with TVI_SORT (lstrcmpW), sort by the program's function on the
//! items' lParams (TVM_SORTCHILDRENCB, the lParams whole in the 64-bit
//! build) and survive functions that do not order (always "after", by a
//! counter, sorting again from inside, deleting a child meanwhile). The
//! selection stays on its item, shown on its new row; a click on a row
//! after the sorts selects the item drawn there. A second tree's items
//! leave their texts (and one its cChildren) to the program
//! (LPSTR_TEXTCALLBACK, TVN_GETDISPINFOA, #733): they are shown, returned,
//! sorted, inserted with TVI_SORT and searched by typing by the texts it
//! gives, TVIF_DI_SETITEM answered once; its rows are joined by dotted
//! lines as on Windows (TVS_HASLINES, #734). A third tree is drawn in the
//! colours TVM_SETBKCOLOR and TVM_SETTEXTCOLOR give, which the GET
//! messages return (#746); unfocused and without TVS_SHOWSELALWAYS it
//! hides its selection (#754), highlights its drop target and draws the
//! insertion mark (#755). A hidden tree's scroll bar comes and goes as
//! its rows outgrow it, before any paint (#759).

use std::path::Path;

const TVSORT_EXE: &[u8] = include_bytes!("../binaries/guests/TVSORT.EXE");
const TVSORT32_EXE: &[u8] = include_bytes!("../binaries/guests/TVSORT32.EXE");

/// A PPM screenshot: its width and its pixels (0xRRGGBB).
fn read_ppm(path: &Path) -> (usize, Vec<u32>) {
    let bytes = std::fs::read(path).expect("the screenshot");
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

/// The pixels of a screenshot in x0..x1, y0..y1 that `wanted` picks.
fn count(path: &Path, (x0, y0, x1, y1): (i32, i32, i32, i32), wanted: impl Fn(u32) -> bool) -> usize {
    let (width, pixels) = read_ppm(path);
    (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| wanted(pixels[y as usize * width + x as usize])).count()
}

#[test]
#[ignore = "drives a program's tree views by the mouse in the headless runner, with waits: `make test-real`"]
fn tree_views_sort_their_items_as_on_windows() {
    for (exe, bytes) in [("TVSORT.EXE", TVSORT_EXE), ("TVSORT32.EXE", TVSORT32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-tvsort-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let shots: Vec<_> = ["sorted", "clicked", "typed"].iter().map(|s| drive.join(format!("{s}.ppm"))).collect();
        // The tree at (40, 40) on the screen, rows 16 high: cherry's
        // label in the eighth row (asserted below); the callback tree at
        // (340, 40): Birds' label in its first row, then "ko" typed.
        let script = format!("f TVSORT 60; t 1; s {}; m 100 160; d; u; t 1; s {}; m 375 48; d; u; t 1; k 75 k; k 79 o; t 1; s {}; k 27; t 5", shots[0].display(), shots[1].display(), shots[2].display());
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_INPUT", &script)
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
        if let Some(keep) = std::env::var_os("OTW_TVSORT_SHOTS") {
            let _ = std::fs::create_dir_all(&keep);
            for file in &shots {
                let _ = std::fs::copy(file, Path::new(&keep).join(format!("{exe}-{}", file.file_name().unwrap().to_string_lossy())));
            }
        }
        for expected in [
            "before Fruit(pear Apple banana(z a) apple 0 cherry) Animals(cat)",
            // lstrcmpiW, stable ("Apple" stays before "apple"); banana's
            // children keep their order though fRecurse is TRUE.
            "children 1: Fruit(0 Apple apple banana(z a) cherry pear) Animals(cat)",
            "caret banana",
            "roots 1: Animals(cat) Fruit(0 Apple apple banana(z a) cherry pear)",
            "leaf 0",
            // TVI_SORT, lstrcmpW: "apple" before "Apple".
            "tvisort Animals(cat) Fruit(0 apple Apple apple banana(z a) cherry kiwi pear)",
            // By the keys down, then up; no lParam cut.
            "cb 0 1: Animals(cat) Fruit(apple 0 pear kiwi cherry banana(z a) Apple apple)",
            "cb 0 1: Animals(cat) Fruit(apple Apple banana(z a) cherry kiwi pear 0 apple)",
            "always 1 20 190",
            "random 1 20 190",
            "nested 1 0 21",
            "deleting 0 20",
            "selected cherry",
            "final Animals(cat) Fruit(apple Apple banana(z a) cherry kiwi pear 0 apple)",
            // #733: the program's texts, sorted by them, TVI_SORT too.
            "cbbefore Birds Mammals(zebra lion Kangaroo) Fish",
            "cbchildren 1: Birds Mammals(Kangaroo lion zebra) Fish",
            "cbtvisort Birds Mammals(Kangaroo koala lion zebra) Fish",
            "cbkids 1",
            // Clicked, then "k" and "ko" typed.
            "cbselected Birds",
            "cbselected Kangaroo",
            "cbselected koala",
            "cbfinal Birds Mammals(Kangaroo koala lion zebra) Fish",
            "fish 1",
            // #746: GET, SET (the old one back), GET, SET -1, GET, for
            // the background and the text; the insertion mark's black.
            "colors -1 -1 4202512 4202512 -1 -1 -1 65535 65535 -1 0 0 255",
            // #755: TVM_SETINSERTMARK; #754: TVGN_DROPHILITE.
            "marks 1 1",
        ] {
            assert!(lines.contains(&expected), "{expected:?} in {context}");
        }
        assert_eq!(lines.iter().filter(|l| **l == "caret banana").count(), 2, "the caret stays on banana: {context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
        // #759: 100 wide, then the scroll bar's width less while expanded.
        let client: Vec<i32> = lines.iter().find_map(|l| l.strip_prefix("chaosclient ")).unwrap_or_else(|| panic!("chaosclient in {context}")).split(' ').map(|n| n.parse().unwrap()).collect();
        assert_eq!(client, [100, 100 - client[3], 100, client[3]], "{exe}: the client width collapsed, expanded, collapsed: {context}");
        assert!(client[3] > 0);
        let at = |name: &str| -> (i32, i32) {
            let line = lines.iter().find(|l| l.starts_with(&format!("at {name} "))).unwrap_or_else(|| panic!("at {name} in {context}"));
            let v: Vec<i32> = line.split(' ').skip(2).map(|n| n.parse().unwrap()).collect();
            (v[0], v[1])
        };
        // banana in the fifth row, cherry in the eighth (rows 16 high
        // from y 40): where the script clicks.
        let (banana, cherry) = (at("banana"), at("cherry"));
        assert_eq!((banana.1, cherry.1), (40 + 4 * 16 + 8, 40 + 7 * 16 + 8), "{context}");
        assert!((cherry.0 - 100).abs() < 10, "the script clicks cherry's label: {cherry:?}");
        // The selection drawn on its item's new row: banana's after the
        // sorts, cherry's after the click.
        let blue = |p: u32| (p & 0xFF) >= 0x80 && (p >> 16) < 0x40;
        let row = |shot: &Path, (x, y): (i32, i32)| count(shot, (x - 15, y - 5, x + 15, y + 5), blue);
        assert_eq!((row(&shots[0], banana) > 150, row(&shots[0], cherry)), (true, 0), "{exe}: banana highlighted after the sorts");
        assert_eq!((row(&shots[1], banana), row(&shots[1], cherry) > 150), (0, true), "{exe}: cherry highlighted after the click");
        let birds = at("Birds");
        assert!((birds.0 - 375).abs() < 12 && birds.1 == 48, "the script clicks Birds' label: {birds:?}");
        // #734: the callback tree's lines, dotted as Windows draws them
        // (COLOR_GRAYTEXT on every other pixel): the top items' column
        // (client x 9) through Mammals' children's rows (client y 32 to
        // 96: dots on the even ones); Birds' button (cChildren 1) at
        // client (5, 6) over them.
        let (width, pixels) = read_ppm(&shots[2]);
        let pixel = |x: i32, y: i32| pixels[y as usize * width + x as usize];
        let (line, white) = (0x6D6D6D, 0xFFFFFF);
        for y in 32..96 {
            assert_eq!(pixel(340 + 9, 40 + y), if y % 2 == 0 { line } else { white }, "{exe}: the line at client y {y}");
        }
        for x in 9..=19 {
            assert_eq!(pixel(340 + x, 40 + 106), if x % 2 == 1 { line } else { white }, "{exe}: Fish's line at client x {x}");
        }
        assert_eq!((pixel(340 + 5, 40 + 6), pixel(340 + 13, 40 + 14), pixel(340 + 9, 40 + 8)), (line, line, 0), "{exe}: Birds' button, a plus");
        // #746: the coloured tree at (40, 320): dark blue behind the
        // rows and inside the buttons, the labels and the signs yellow,
        // the lines and the boxes' edges grey still. Night's button (a
        // minus) at client (5, 6), Day's (a plus) at (5, 54).
        let (back, text) = (0x102040, 0xFFFF00);
        let col = |x: i32, y: i32| pixel(40 + x, 320 + y);
        assert_eq!((col(250, 150), col(299, 199), col(150, 70)), (back, back, back), "{exe}: the coloured tree's background");
        assert_eq!((col(5, 6), col(6, 7), col(7, 10), col(11, 10), col(9, 8)), (line, back, text, text, back), "{exe}: Night's button, a yellow minus");
        assert_eq!((col(5, 54), col(9, 56), col(7, 58), col(6, 55)), (line, text, text, back), "{exe}: Day's button, a yellow plus");
        assert_eq!((col(9, 16), col(9, 17)), (line, back), "{exe}: the dotted line");
        let yellow = |p: u32| p == text;
        for (name, y) in [("Night", 0), ("owl", 16), ("Day", 48)] {
            let x = if name == "owl" { 38 } else { 19 };
            assert!(count(&shots[2], (40 + x, 320 + y, 40 + x + 40, 320 + y + 16), yellow) > 10, "{exe}: {name}'s label in yellow");
            assert_eq!(count(&shots[2], (40 + x, 320 + y, 40 + x + 40, 320 + y + 16), |p| p == 0), 0, "{exe}: {name}'s label not black");
        }
        // #754: owl (selected, its tree unfocused, no
        // TVS_SHOWSELALWAYS) with nothing grey behind it; moon, the drop
        // target, highlighted. #755: the insertion mark, red, at the top
        // of Day's row (client y 48 and 49), not below it.
        let grey = |p: u32| p == 0xF0F0F0 || p == 0xC0C0C0;
        assert_eq!(count(&shots[2], (40 + 38, 320 + 16, 40 + 78, 320 + 32), grey), 0, "{exe}: owl's selection hidden");
        assert!(count(&shots[2], (40 + 38, 320 + 32, 40 + 68, 320 + 48), blue) > 100, "{exe}: moon highlighted");
        let red = |p: u32| p == 0xFF0000;
        assert!(count(&shots[2], (40 + 15, 320 + 48, 40 + 60, 320 + 50), red) > 40, "{exe}: the insertion mark before Day");
        assert_eq!(count(&shots[2], (40 + 30, 320 + 53, 40 + 60, 320 + 64), red), 0, "{exe}: only there");
        let _ = std::fs::remove_dir_all(&drive);
    }
}
