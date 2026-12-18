//! List views that sort their items (#712), in the headless runner, by the
//! mouse: `LVSORT.EXE` and `LVSORT32.EXE` (scripts/guests/lvsort.c, built
//! by scripts/build-lvsort-guest.sh) fill an LVS_SORTASCENDING and an
//! LVS_SORTDESCENDING list (each item goes where lstrcmpW puts its label,
//! a label the parent gives is refused, a renamed item moves), sort a
//! hidden list with callbacks that do not order (always "after", by a
//! counter, sorting again from inside, deleting an item meanwhile) and
//! sort a report list of files when a column title is clicked: "Name" by
//! LVM_SORTITEMS (lParams), twice (up, then down), "Size" by
//! LVM_SORTITEMSEX (indexes, read back with LVM_GETITEMTEXT inside the
//! callback), marking the column with a sort arrow; the selection stays on
//! its item. The script looks at the screen as it goes.

use std::path::Path;

const LVSORT_EXE: &[u8] = include_bytes!("../binaries/guests/LVSORT.EXE");
const LVSORT32_EXE: &[u8] = include_bytes!("../binaries/guests/LVSORT32.EXE");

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
#[ignore = "drives a program's list views by the mouse in the headless runner, with waits: `make test-real`"]
fn list_views_sort_their_items_as_on_windows() {
    for (exe, bytes) in [("LVSORT.EXE", LVSORT_EXE), ("LVSORT32.EXE", LVSORT32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-lvsort-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let shots: Vec<_> = ["first", "name-up", "name-down", "size-up"].iter().map(|s| drive.join(format!("{s}.ppm"))).collect();
        // The window's client at (40, 40): the files' header on top,
        // "Name" 0..150, "Size" 150..250.
        let script = format!(
            "f LVSORT 60; t 1; s {}; m 100 48; d; u; t 1; s {}; m 100 48; d; u; t 1; s {}; m 240 48; d; u; t 1; s {}; k 27; t 5",
            shots[0].display(),
            shots[1].display(),
            shots[2].display(),
            shots[3].display()
        );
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
        if let Some(keep) = std::env::var_os("OTW_LVSORT_SHOTS") {
            let _ = std::fs::create_dir_all(&keep);
            for file in &shots {
                let _ = std::fs::copy(file, Path::new(&keep).join(format!("{exe}-{}", file.file_name().unwrap().to_string_lossy())));
            }
        }
        // Sorted lists: where each item went and the order (lstrcmpW's:
        // "apple" before "Apple", digits first); a callback label
        // refused; "banana" renamed moves to the end.
        // Callbacks that do not order: the items all kept; a sort inside
        // a sort fails; one whose rows changed meanwhile fails, the
        // deleted row gone.
        // Column clicks: by name up (lstrcmpiA), down, by size up.
        for expected in [
            "asc 0 0 1 0 0 4: 0 apple Apple banana cherry pear",
            "desc 0 1 1 3 4 1: pear cherry banana Apple apple 0",
            "callback -1 6",
            "relabel 0 apple Apple cherry pear zucchini",
            "always 1 20 190",
            "random 1 20 190",
            "nested 1 0 20",
            "deleting 0 19",
            // #725: a negative index fails in an unsorted list, past the
            // end is last, a subitem fails; a sorted list places it.
            "insert 0 -1 1 -1 1: a mid far",
            "sortedinsert 4: 0 apple Apple cherry kiwi pear zucchini",
            "sorted 0 1 1: alpha.exe Beta.ini gamma readme.txt Zeta.dll",
            "sorted 0 -1 1: Zeta.dll readme.txt gamma Beta.ini alpha.exe",
            "sorted 1 1 1: Beta.ini Zeta.dll gamma readme.txt alpha.exe",
            "final Beta.ini Zeta.dll gamma readme.txt alpha.exe",
        ] {
            assert!(lines.contains(&expected), "{expected:?} in {context}");
        }
        assert_eq!(lines.iter().filter(|l| **l == "selected alpha.exe").count(), 3, "the selection stays on its item: {context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
        // The selected row (alpha.exe), highlighted: the third row at
        // first, the first sorted up, the last sorted down, the last by
        // size. Rows 16 high under the header.
        let blue = |p: u32| (p & 0xFF) >= 0x80 && (p >> 16) < 0x40;
        let row = |shot: &Path, index: i32| count(shot, (45, 40 + 20 + 16 * index, 150, 40 + 20 + 16 * index + 12), blue);
        for (shot, selected) in [(&shots[0], 2), (&shots[1], 0), (&shots[2], 4), (&shots[3], 4)] {
            for index in 0..5 {
                let n = row(shot, index);
                assert_eq!(n > 400, index == selected, "{exe} {}: row {index} highlighted {n}", shot.display());
            }
        }
        // The sort arrow (the header's grey, 0xA0A0A0): none at first;
        // beside "Name" (its title ends at x 75) point up, then down; at
        // the end beside "Size" (right-aligned, ending at 287) alone. Its
        // rows y 47..=50: up widens downwards, down narrows.
        let grey = |p: u32| p == 0xA0A0A0;
        let arrow = |shot: &Path, x: (i32, i32), y: i32| count(shot, (x.0, y, x.1, y + 1), grey);
        let (name, size) = ((75, 180), (240, 287));
        let way = |shot: &Path, x: (i32, i32)| (arrow(shot, x, 47), arrow(shot, x, 50));
        assert_eq!((way(&shots[0], name), way(&shots[0], size)), ((0, 0), (0, 0)), "{exe}: no arrow at first");
        assert_eq!((way(&shots[1], name), way(&shots[1], size)), ((1, 7), (0, 0)), "{exe}: up on Name");
        assert_eq!((way(&shots[2], name), way(&shots[2], size)), ((7, 1), (0, 0)), "{exe}: down on Name");
        assert_eq!((way(&shots[3], name), way(&shots[3], size)), ((0, 0), (1, 7)), "{exe}: up on Size");
        let _ = std::fs::remove_dir_all(&drive);
    }
}
