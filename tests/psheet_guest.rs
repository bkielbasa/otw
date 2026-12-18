//! A property sheet shows a tab for each page, titled in Unicode (#732),
//! in the headless runner: `PSHEET.EXE` and `PSHEET32.EXE`
//! (scripts/guests/psheet.c, built by scripts/build-psheet-guest.sh) show
//! a PropertySheetW of pages titled by PSP_USETITLE and by their
//! templates' captions, add one (PSM_ADDPAGE) and remove one
//! (PSM_REMOVEPAGE) once it is up. The tabs hold the titles whole
//! (TCM_GETITEMW); Ctrl+Tab and Ctrl+PgDn go to the next page, a click on
//! a tab to its page, each asking the page shown to let go
//! (PSN_KILLACTIVE, which one page refuses once); PSM_CHANGED enables
//! Apply; Enter is OK, PSN_APPLY with lParam TRUE to every page made. A
//! wizard (PSH_WIZARD) has its tab control hidden.
//!
//! Each tab shows its page's icon (#766): PSP_USEHICON's handle and
//! PSP_USEICONID's icon resource, in the tab control's image list.
//!
//! Its menus keep their items' text whole (#771): Polish, Japanese and
//! an emoji from MENU and MENUEX resources and the W functions, read
//! back by GetMenuStringW and GetMenuItemInfoW, the A functions' in the
//! code page; a window shows them as its menu bar, opened by Alt+Ż and
//! chosen by a Japanese item's mnemonic, a key no item has asked of the
//! program by WM_MENUCHAR.
//!
//! First the program reads its string table (Polish, Japanese, an emoji)
//! with LoadStringW, whole and not through the code page (#767), and the
//! runner lists none of its imports as missing (SetWindowLongPtrW, served
//! by SetWindowLongW in a 64-bit program, #768).

use std::path::Path;

const PSHEET_EXE: &[u8] = include_bytes!("../binaries/guests/PSHEET.EXE");
const PSHEET32_EXE: &[u8] = include_bytes!("../binaries/guests/PSHEET32.EXE");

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
#[ignore = "drives a program's property sheet by keys and the mouse in the headless runner, with waits: `make test-real`"]
fn a_property_sheet_shows_a_tab_for_each_page() {
    for (exe, bytes) in [("PSHEET.EXE", PSHEET_EXE), ("PSHEET32.EXE", PSHEET32_EXE)] {
        let drive = std::env::temp_dir().join(format!("otw-psheet-{}-{exe}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let shots: Vec<_> = ["first", "third", "back", "wizard", "menubar", "menupopup", "menuplik"].iter().map(|s| drive.join(format!("{s}.ppm"))).collect();
        // Ctrl+Tab, Ctrl+PgDn, a click on the first tab (10, 10 in the
        // tab control, id 0x3020), Ctrl+Tab again (refused), Enter; then
        // the wizard, Escape.
        // First the menu window: Alt+Ż opens "&Żółw", J chooses "日本語(&J)";
        // Alt+Ł matches no item (WM_MENUCHAR: the program names "&Plik
        // ✓"), X none in that popup (WM_MENUCHAR: "&Koniec"), which closes
        // the window.
        let script = format!(
            "f MENUTEST 60; t 1; s {}; kd 18; k 0x5A ż; ku 18; t 1; s {}; k 0x4A j; t 1; kd 18; k 0x4C ł; ku 18; t 1; s {}; k 0x58 x; t 2; \
             f PSHEET 60; t 1; s {}; kd 17; k 9; ku 17; t 1; kd 17; k 34; ku 17; t 1; s {}; m #0x3020 10 10; d; u; t 1; kd 17; k 9; ku 17; t 1; s {}; k 13; t 2; f PSHEET 30; t 1; s {}; k 27; t 3",
            shots[4].display(),
            shots[5].display(),
            shots[6].display(),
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
        if let Some(keep) = std::env::var_os("OTW_PSHEET_SHOTS") {
            let _ = std::fs::create_dir_all(&keep);
            for file in &shots {
                let _ = std::fs::copy(file, Path::new(&keep).join(format!("{exe}-{}", file.file_name().unwrap().to_string_lossy())));
            }
            let _ = std::fs::write(Path::new(&keep).join(format!("{exe}-stdout.txt")), stdout.as_bytes());
        }
        // The string table whole: lengths in UTF-16 units (the emoji is
        // two), cut to the buffer, a pointer to the resource's text.
        let strings: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("loadstring") || l.starts_with("formatmessage")).collect();
        assert_eq!(
            strings,
            [
                "loadstring 101 17 same",
                "loadstring 102 8 same",
                "loadstring 103 10 same",
                "loadstringcut 4 same",
                "loadstringptr 10 same",
                "loadstringmissing 0",
                "formatmessage 14 same",
            ],
            "{context}"
        );
        assert!(!context.contains("missing implementations"), "{context}");
        // The menus whole (#771): from the MENU resource by LoadMenuW and
        // LoadMenuA, the MENUEX one by LoadMenuIndirectW, and as the W
        // functions set them; lengths in UTF-16 units; the A functions'
        // the code page's, '?' for what it lacks.
        let menus: Vec<&str> = lines.iter().copied().filter(|l| ["menu", "command"].iter().any(|w| l.starts_with(w))).collect();
        assert_eq!(
            menus,
            [
                "menu bar0 5 same",
                "menu bar1 7 same",
                "menu 2001 14 same",
                "menu 2002 7 same",
                "menu 2003 10 same",
                "menua 2002 7 ???(&J)",
                "menulength 10",
                "menu loadmenua 14 same",
                "menu menuex 9 same",
                "menu menuex2101 5 same",
                "menu append 12 same",
                "menu insert 12 same",
                "menu modify 13 same",
                "menu insertitem 11 same",
                "menu setitem 12 same",
                "menuinfolength 12",
                "menu menuinfo 12 same",
                "menua menuinfo 12 Ustawiony ??",
                // Alt+Ż, then J: "日本語(&J)".
                "command 2002",
                // Alt+Ł: no item's; WM_MENUCHAR with Ł as UTF-16 from the
                // menu bar (flags 0), then X with MF_POPUP from "&Plik ✓".
                "menuchar 0142 0",
                "menuchar 0078 16",
                "command 2010",
                "menuwindow done 1",
            ],
            "{context}"
        );
        // The events in order: what the sheet did, and when.
        let events: Vec<&str> = lines.iter().copied().filter(|l| ["init", "setactive", "killactive", "refused", "apply ", "result", "added", "removed", "tabs ", "tabtext", "tabshown", "applyenabled", "wizard"].iter().any(|w| l.starts_with(w))).collect();
        assert_eq!(
            events,
            [
                "added 1",
                "removed 1",
                "tabs 3",
                "tabtext 0 same",
                "tabtext 1 same",
                "tabtext 2 same",
                "tabshown 1",
                "applyenabled 0",
                "init 1",
                "setactive 1",
                // Ctrl+Tab: page 2 made (PSM_CHANGED: Apply enabled).
                "killactive 1",
                "init 2",
                "applyenabled 1",
                "setactive 2",
                // Ctrl+PgDn: the added page.
                "killactive 2",
                "init 4",
                "setactive 4",
                // The first tab clicked.
                "killactive 4",
                "setactive 1",
                // Ctrl+Tab refused.
                "killactive 1",
                "refused 1",
                // Enter: OK.
                "killactive 1",
                "apply 1 1",
                "apply 2 1",
                "apply 4 1",
                "result 1",
                "wizardtabs 0 2",
                "init 0",
                "setactive 0",
                "wizard result 0",
            ],
            "{context}"
        );
        let at = |name: &str| -> (i32, i32, i32, i32) {
            let line = lines.iter().find(|l| l.starts_with(&format!("at {name} "))).unwrap_or_else(|| panic!("at {name} in {context}"));
            let v: Vec<i32> = line.split(' ').skip(2).map(|n| n.parse().unwrap()).collect();
            (v[0], v[1], v[2], v[3])
        };
        let (tabs, tab0, page) = (at("tabs"), at("tab0"), at("page"));
        // The first tab at the tab control's top left; the page below the
        // tabs, inside the tab control.
        assert!(tab0.0 >= tabs.0 && tab0.0 <= tabs.0 + 4 && tab0.1 >= tabs.1 && tab0.1 <= tabs.1 + 4, "{tabs:?} {tab0:?}");
        assert!(page.1 >= tab0.1 + tab0.3, "the page below the tabs: {tab0:?} {page:?}");
        assert!(page.0 > tabs.0 && page.0 + page.2 < tabs.0 + tabs.2 && page.1 + page.3 < tabs.1 + tabs.3, "inside: {tabs:?} {page:?}");
        // The tabs' labels drawn: dark text in the strip of tabs, in the
        // first screenshot and in the one after the click.
        let strip = (tabs.0, tabs.1, tabs.0 + tabs.2, tab0.1 + tab0.3);
        let dark = |p: u32| (p >> 16 & 0xFF) + (p >> 8 & 0xFF) + (p & 0xFF) < 200;
        for shot in [&shots[0], &shots[2]] {
            assert!(count(shot, strip, dark) > 80, "{exe}: the tabs' labels in {}", shot.display());
        }
        // #766: the tabs show their pages' icons: page 1's (PSP_USEHICON,
        // blue) and the added page's (a copy of it) and page 2's
        // (PSP_USEICONID, red) in the tab control's image list, each
        // drawn in its tab left of its title.
        let images: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("tabimage")).collect();
        assert_eq!(images, ["tabimage 0 0", "tabimage 1 1", "tabimage 2 2", "tabimages 3"], "{context}");
        let blue = |p: u32| p == 0x1020E0;
        let red = |p: u32| p == 0xE01010;
        let first = (tab0.0, tab0.1, tab0.0 + tab0.2, tab0.1 + tab0.3);
        let next = (tab0.0 + tab0.2, tab0.1, tab0.0 + tab0.2 + 140, tab0.1 + tab0.3);
        assert!(count(&shots[0], first, blue) >= 200, "{exe}: page 1's icon in its tab");
        assert!(count(&shots[0], next, red) >= 200, "{exe}: page 2's icon in the next tab");
        assert_eq!(count(&shots[0], first, red), 0, "{exe}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
        let _ = std::fs::remove_dir_all(&drive);
    }
}
