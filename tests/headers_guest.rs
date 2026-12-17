//! A header control's filter row and checkboxes (#608), drop-down and
//! overflow buttons and keyboard focus (#619), in the headless runner, by
//! the mouse and keyboard: `HEADERS.EXE` and `HEADERS32.EXE`
//! (scripts/guests/headers.c, built by scripts/build-headers-guest.sh)
//! make a SysHeader32 with HDS_FILTERBAR, HDS_CHECKBOXES and HDS_OVERFLOW
//! (a string filter "abc", a number filter 42, a date filter on a split
//! item, a ticked checkbox, a last item past the right) and a list view
//! with LVS_EX_CHECKBOXES whose header has a checkbox, and write what
//! they are told. The script clicks the header's checkbox (the program
//! unticks it), types "xy" into the first filter and presses Enter,
//! clicks the second filter's button (the program answers that the
//! filter changed), clicks the list's header checkbox (the list ticks
//! every item itself, #636), types a date into the third filter's date picker, clicks the third
//! item's drop-down part and the overflow button (the program gives the
//! header the focus), moves the focus with Left to the first item and
//! ticks its checkbox with Space, and closes with Escape on the header;
//! it looks at the screen as it goes.

use std::path::Path;

const HEADERS_EXE: &[u8] = include_bytes!("../binaries/guests/HEADERS.EXE");
const HEADERS32_EXE: &[u8] = include_bytes!("../binaries/guests/HEADERS32.EXE");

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

/// The dark pixels of a screenshot in x0..x1, y0..y1.
fn dark(path: &Path, (x0, y0, x1, y1): (i32, i32, i32, i32)) -> usize {
    let (width, pixels) = read_ppm(path);
    (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| (0..3).all(|i| pixels[y as usize * width + x as usize] >> (8 * i) & 0xFF < 0x80)).count()
}

#[test]
#[ignore = "drives a program's header by the mouse in the headless runner, with waits: `make test-real`"]
fn a_programs_header_filters_and_checkboxes_work_by_the_mouse() {
    for (exe, bytes) in [("HEADERS.EXE", HEADERS_EXE), ("HEADERS32.EXE", HEADERS32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-headers-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let (first, mid, last) = (drive.join("first.ppm"), drive.join("mid.ppm"), drive.join("last.ppm"));
        // The window's client at (40, 40): the header 36 high (titles,
        // then filters), "Name" 0..120 (its checkbox at 4..17, 2..15),
        // "Size" 120..220 (its filter's button 204..220), "Date"
        // 220..310 (its drop-down part 294..310, its filter 220..294),
        // the overflow button 344..360; the list at (0, 80), its header
        // 18 high, its checkbox likewise.
        // The date filter is a date picker (#626) on its month: "01",
        // "05", "2027", each field moving on to the next.
        let date = "k 48 0; k 49 1; k 48 0; k 53 5; k 50 2; k 48 0; k 50 2; k 55 7";
        let script = format!(
            "f HDRTEST 60; t 1; s {}; m 50 48; d; u; t 1; m 100 67; d; u; t 1; k 88 x; k 89 y; t 1; k 13; t 1; \
             m 252 67; d; u; t 1; m 50 128; d; u; t 1; m 300 67; d; u; t 1; {date}; t 1; k 13; t 1; \
             m 340 48; t 1; s {}; d; u; t 1; m 392 48; d; u; t 1; k 37; k 37; k 37; t 1; k 32; t 1; s {}; k 27; t 5",
            first.display(),
            mid.display(),
            last.display()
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
        // HDM_LAYOUT: twice the titles' height; the old timeout 1000 ms.
        // The checkbox: HDN_ITEMSTATEICONCLICK with HDF_STRING |
        // HDF_CHECKBOX | HDF_CHECKED, no title click. The filter typed:
        // begun, changed to "xy" (string), ended. The button: its
        // rectangle, then the filter changed (the number 42 still). The
        // list's header checkbox: kept by the list, which ticks every item
        // (LVN_ITEMCHANGED) and the checkbox itself (#636). At the end the
        // checkbox is clear and the filter "xy"; both items ticked, the
        // list's header checkbox too.
        // #619: HDM_SETFILTERCHANGETIMEOUT 0 changes nothing,
        // HDM_EDITFILTER is TRUE without a filter row; the drop-down
        // part's and overflow button's rectangles (the latter on the
        // screen); the date typed (a Tuesday); the drop-down and overflow
        // clicks; three Lefts from the last item to the first, Space
        // ticking its checkbox again, Escape on the header.
        let expected_619 = [
            "keep 1000",
            "editfilter 1",
            "dropdownrect 294 0 310 18",
            "overflowrect 1 384 40 400",
            "change 2 2 2027-01-05 2",
            "dropdown 2",
            "overflow 3",
            "key 3 37",
            "key 2 37",
            "key 1 37",
            "key 0 32",
            "stateicon 0 16448",
            "key 0 27",
        ];
        for expected in ["header 36", "timeout 1000", "stateicon 0 16576", "begin 0", "change 0 0 xy", "end 0", "button 1 204 18 220", "change 1 1 42", "listitem 0", "listitem 1", "listchecked 2", "listheader 16576", "final 0 16576 xy"].into_iter().chain(expected_619) {
            assert!(lines.contains(&expected), "{expected:?} in {context}");
        }
        assert!(!lines.iter().any(|l| l.starts_with("click")), "a checkbox is no title click: {context}");
        assert!(!lines.iter().any(|l| l.starts_with("liststate")), "the list keeps its header's checkbox click: {context}");
        let at = |line: &str| lines.iter().position(|l| *l == line).unwrap();
        assert!(at("begin 0") < at("change 0 0 xy") && at("change 0 0 xy") < at("end 0"), "{context}");
        assert!(at("key 1 37") < at("key 0 32") && at("key 0 32") < at("stateicon 0 16448"), "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
        // Before: the header's checkbox ticked, "abc" in the first
        // filter, a funnel on each button, the date in the third, the
        // overflow button's chevron; no drop-down arrow (the pointer is
        // elsewhere); the list's items not ticked.
        assert!(dark(&first, (46, 44, 55, 53)) >= 10, "the checkbox ticked at first");
        assert!(dark(&first, (46, 62, 140, 74)) >= 10, "\"abc\" in the first filter");
        assert!(dark(&first, (246, 62, 258, 74)) >= 10, "the funnel on the second's button");
        assert!(dark(&first, (262, 62, 334, 74)) >= 10, "the date in the third filter");
        assert!(dark(&first, (386, 43, 398, 55)) >= 10, "the overflow button's chevron");
        assert_eq!(dark(&first, (336, 43, 349, 55)), 0, "no drop-down arrow");
        assert_eq!(dark(&first, (44, 141, 53, 150)), 0, "the first item not ticked");
        // Then, the pointer on "Date": the checkbox clear, "xy" in the
        // filter, both items ticked, the drop-down arrow.
        assert_eq!(dark(&mid, (46, 44, 55, 53)), 0, "the checkbox cleared");
        assert!(dark(&mid, (46, 62, 140, 74)) >= 5, "\"xy\" in the first filter");
        for row in [0, 16] {
            assert!(dark(&mid, (44, 141 + row, 53, 150 + row)) >= 10, "the item at {row} ticked");
        }
        assert!(dark(&mid, (336, 43, 349, 55)) >= 6, "the drop-down arrow");
        // At the end: the checkbox ticked again (Space), the focus
        // rectangle on the first item, left of its checkbox.
        assert!(dark(&last, (46, 44, 55, 53)) >= 10, "the checkbox ticked by Space");
        assert!(dark(&last, (43, 43, 44, 55)) >= 3, "the focus rectangle");
        if let Some(keep) = std::env::var_os("OTW_HEADERS_SHOTS") {
            let _ = std::fs::create_dir_all(&keep);
            for file in [&first, &mid, &last] {
                let _ = std::fs::copy(file, Path::new(&keep).join(format!("{exe}-{}", file.file_name().unwrap().to_string_lossy())));
            }
        }
        let _ = std::fs::remove_dir_all(&drive);
    }
}
