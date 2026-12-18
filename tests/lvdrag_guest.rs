//! A list view selecting several items and starting drags itself
//! (#741, #742, #743, #744), in the headless runner, by the mouse and the
//! keyboard: `LVDRAG.EXE begindrag` (scripts/guests/lvdrag.c, built by
//! scripts/build-lvdrag-guest.sh) leaves the selection to the list and
//! starts its drag (DoDragDrop) on LVN_BEGINDRAG. The script clicks an
//! item, adds one with Ctrl, a range with Shift, presses on a selected
//! item and drags (LVN_BEGINDRAG with every selected item kept), clicks
//! a selected item without moving (it alone), drags one with the right
//! button (LVN_BEGINRDRAG), right-clicks one (NM_RCLICK) and ends with
//! Esc. The guest tells what it was told (and the items selected then)
//! with OutputDebugString.
//!
//! Then a marquee and the paging keys in the same list (#764), and a
//! virtual list of 100 million rows (`LVDRAG.EXE virtual`, #765) selected
//! in ranges and all at once.

#[path = "common/test_dir.rs"]
mod test_dir;

const LVDRAG_EXE: &[u8] = include_bytes!("../binaries/guests/LVDRAG.EXE");

#[test]
#[ignore = "drives a program's list view by the mouse in the headless runner: `make test-real`"]
fn a_list_view_selects_several_items_and_tells_its_parent_of_drags() {
    let drive = test_dir::TestDir::new("lvdrag");
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::write(drive.join("OTW").join("LVDRAG.EXE"), LVDRAG_EXE).unwrap();
    // In the list (control 1): its header on top, rows 16 high under it;
    // the middle of row i at 20 + 16 i + 8.
    let row = |i: i32| 28 + 16 * i;
    let click = |i: i32| format!("m #1 40 {}; d; u; t 1", row(i));
    let script = [
        "f LVDRAG 60".to_string(),
        "t 1".to_string(),
        click(0),
        format!("kd 17; {}; ku 17", click(2)),
        format!("kd 16; {}; ku 16", click(3)),
        format!("kd 17; {}; ku 17", click(0)),
        // Pressed on selected item 2, dragged 30 pixels: all three go.
        format!("m #1 40 {}; d; m #1 50 {}; m #1 70 {}; t 1; u; t 1", row(2), row(2), row(2) + 10),
        click(1),
        format!("m #1 40 {}; rd; m #1 60 {}; ru; t 1", row(3), row(3)),
        format!("m #1 40 {}; rd; ru; t 1", row(0)),
        "k 27; t 3".to_string(),
    ]
    .join("; ");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW").join("LVDRAG.EXE"))
        .args(["--args", "40 40 begindrag"])
        .env("OTW_DRIVE_C", drive.as_os_str())
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_DEBUG_STRINGS", "1")
        .env("OTW_INPUT", &script)
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let context = format!("stdout:\n{}\nstderr:\n{stderr}", String::from_utf8_lossy(&output.stdout));
    // Each line comes in three OutputDebugStringA calls ("LVDRAG: ", the
    // text, "\n"), each "[debug] " on the runner's stderr.
    let told: Vec<String> = stderr.lines().filter(|l| l.starts_with("[debug] LVDRAG: ")).map(|l| l.replace("[debug]", "").trim().trim_start_matches("LVDRAG: ").trim().to_string()).collect();
    let told: Vec<&str> = told.iter().map(String::as_str).collect();
    let expected = [
        "LVDRAG ready (LVN_BEGINDRAG)".to_string(),
        "LVDRAG click item 0 selected 0".to_string(),
        "LVDRAG click item 2 selected 0,2".to_string(),
        "LVDRAG click item 3 selected 2,3".to_string(),
        "LVDRAG click item 0 selected 0,2,3".to_string(),
        format!("LVDRAG begindrag item 2 at 40,{} selected 0,2,3", row(2)),
        "LVDRAG click item 1 selected 1".to_string(),
        format!("LVDRAG beginrdrag item 3 at 40,{} selected 3", row(3)),
        "LVDRAG rclick item 0 selected 0".to_string(),
    ];
    let mut at = 0;
    for line in &expected {
        let found = told[at..].iter().position(|l| l == line);
        assert!(found.is_some(), "{line:?} after {:?} in {told:#?}\n{context}", told.get(at.saturating_sub(1)));
        at += found.unwrap() + 1;
    }
    assert!(told.iter().any(|l| l.starts_with("LVDRAG dragging 3 selected")), "the drag of the three: {told:#?}");
    assert!(told.iter().any(|l| l.starts_with("LVDRAG drag 1:")), "DoDragDrop ended: {told:#?}");
    // No click after the drag: the release was the drag's.
    let dragged = told.iter().position(|l| l.contains("begindrag item 2")).unwrap();
    assert_eq!(told[dragged..].iter().find(|l| l.contains(" click ")), Some(&"LVDRAG click item 1 selected 1"), "{told:#?}");
    assert!(context.contains("guest exited with status 0x00000000"), "{context}");
}

/// Run LVDRAG.EXE with `args` and the input `script`; the lines it told
/// (its OutputDebugStrings), and all it printed.
fn run_lvdrag(name: &str, args: &str, script: &str) -> (Vec<String>, String) {
    let drive = test_dir::TestDir::new(name);
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::write(drive.join("OTW").join("LVDRAG.EXE"), LVDRAG_EXE).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW").join("LVDRAG.EXE"))
        .args(["--args", args])
        .env("OTW_DRIVE_C", drive.as_os_str())
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_DEBUG_STRINGS", "1")
        .env("OTW_INPUT", script)
        .env_remove("OTW_IDLE_EXIT")
        .output()
        .expect("otw-vm runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let context = format!("stdout:\n{}\nstderr:\n{stderr}", String::from_utf8_lossy(&output.stdout));
    let told = stderr.lines().filter(|l| l.starts_with("[debug] LVDRAG: ")).map(|l| l.replace("[debug]", "").trim().trim_start_matches("LVDRAG: ").trim().to_string()).collect();
    (told, context)
}

/// `expected`, in order, among `told`.
fn assert_told_in_order(told: &[String], expected: &[String], context: &str) {
    let mut at = 0;
    for line in expected {
        let found = told[at..].iter().position(|l| l == line);
        assert!(found.is_some(), "{line:?} after {:?} in {told:#?}\n{context}", told.get(at.saturating_sub(1)));
        at += found.unwrap() + 1;
    }
}

/// A screenshot command for the script when LVDRAG_SHOTS names a folder
/// (to look at the marquee being drawn), else nothing.
fn shot(name: &str) -> String {
    std::env::var("LVDRAG_SHOTS").map(|dir| format!("s {dir}/{name}.ppm; ")).unwrap_or_default()
}

#[test]
#[ignore = "drives a program's list view by the mouse in the headless runner: `make test-real`"]
fn a_list_view_selects_with_a_marquee_and_pages_with_the_keys() {
    let row = |i: i32| 28 + 16 * i;
    // Under the four rows: no item.
    let below = 150;
    let script = [
        "f LVDRAG 60".to_string(),
        "t 1".to_string(),
        format!("m #1 40 {}; d; u; t 1", row(0)),
        // Pressed under the rows, dragged up into row 1: rows 1 to 3.
        format!("m #1 40 {below}; d; m #1 45 {}; m #1 50 120; m #1 60 {}; t 1; {}u; t 1; k 116; t 1", below - 10, row(1), shot("marquee")),
        // With Ctrl, from under the rows up into row 2: 2 and 3 toggle.
        format!("kd 17; m #1 40 {below}; d; m #1 45 {}; m #1 60 {}; u; ku 17; t 1; k 116; t 1", below - 10, row(2)),
        // Home, PgDn: the bottom row shown; Shift+PgUp: to the top.
        "k 36; k 34; t 1; k 116; t 1".to_string(),
        "kd 16; k 33; ku 16; t 1; k 116; t 1".to_string(),
        "k 27; t 3".to_string(),
    ]
    .join("; ");
    let (told, context) = run_lvdrag("lvmarquee", "40 40 begindrag", &script);
    let expected: Vec<String> = [
        "LVDRAG ready (LVN_BEGINDRAG)",
        "LVDRAG click item 0 selected 0",
        "LVDRAG marquee",
        "LVDRAG count 3 selected 1,2,3 focused 0",
        "LVDRAG marquee",
        "LVDRAG count 1 selected 1 focused 0",
        "LVDRAG count 1 selected 3 focused 3",
        "LVDRAG count 4 selected 0,1,2,3 focused 0",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_told_in_order(&told, &expected, &context);
    // A marquee is no click.
    assert!(!told.iter().any(|l| l.contains("click item -1")), "{told:#?}");
    assert!(context.contains("guest exited with status 0x00000000"), "{context}");
}

/// #776: in its report view (no LVS_EX_FULLROWSELECT) a press right of
/// an item's label, in its 200-pixel column, is on no item, as on
/// Windows: a click there deselects all (NM_CLICK of -1), and a drag
/// from there is a marquee over the rows it touches, not a drag of the
/// item.
#[test]
#[ignore = "drives a program's list view by the mouse in the headless runner: `make test-real`"]
fn a_press_right_of_a_label_is_on_no_item() {
    let row = |i: i32| 28 + 16 * i;
    let script = [
        "f LVDRAG 60".to_string(),
        "t 1".to_string(),
        format!("m #1 40 {}; d; u; t 1", row(1)),
        // Right of "alpha.txt": no item.
        format!("m #1 150 {}; d; u; t 1; k 116; t 1", row(0)),
        // Pressed there and dragged down into row 2: rows 0 to 2.
        format!("m #1 150 {}; d; m #1 152 {}; m #1 155 {}; m #1 160 {}; t 1; {}u; t 1; k 116; t 1", row(0), row(0) + 6, row(1), row(2), shot("label-marquee")),
        "k 27; t 3".to_string(),
    ]
    .join("; ");
    let (told, context) = run_lvdrag("lvlabel", "40 40 begindrag", &script);
    let expected: Vec<String> = ["LVDRAG ready (LVN_BEGINDRAG)", "LVDRAG click item 1 selected 1", "LVDRAG click item -1 selected", "LVDRAG count 0 selected", "LVDRAG marquee", "LVDRAG count 3 selected 0,1,2"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let told: Vec<String> = told.iter().map(|l| l.split(" focused").next().unwrap().trim().to_string()).collect();
    assert_told_in_order(&told, &expected, &context);
    assert!(!told.iter().any(|l| l.contains("begindrag item")), "no drag of an item: {told:#?}");
    assert!(context.contains("guest exited with status 0x00000000"), "{context}");
}

#[test]
#[ignore = "drives a program's list view by the mouse in the headless runner: `make test-real`"]
fn a_virtual_list_of_100_million_rows_selects_ranges_and_all_rows() {
    let row = |i: i32| 28 + 16 * i;
    let script = [
        "f LVDRAG 60".to_string(),
        "t 1".to_string(),
        format!("m #1 40 {}; d; u; t 1", row(2)),
        // Shift+End: rows 2 to the last, one LVN_ODSTATECHANGED.
        "kd 16; k 35; ku 16; t 1; k 116; t 1".to_string(),
        // Ctrl+A: all of them, LVN_ITEMCHANGED of row -1.
        "kd 17; k 65; ku 17; t 1; k 116; t 1".to_string(),
        // Home, then Shift+click on row 3 of those shown: rows 0 to 3.
        "k 36; t 1".to_string(),
        format!("kd 16; m #1 40 {}; d; u; ku 16; t 1; k 116; t 1", row(3)),
        "k 27; t 3".to_string(),
    ]
    .join("; ");
    let (told, context) = run_lvdrag("lvvirtual", "40 40 virtual", &script);
    let expected: Vec<String> = [
        "LVDRAG ready (virtual)",
        "LVDRAG click item 2 selected 2",
        "LVDRAG all new 0 old 2",
        "LVDRAG od 2..99999999 new 2 old 0",
        "LVDRAG count 99999998 selected 2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21 focused 99999999",
        "LVDRAG all new 2 old 0",
        "LVDRAG count 100000000 selected 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20 focused 99999999",
        "LVDRAG all new 0 old 2",
        "LVDRAG od 0..3 new 2 old 0",
        "LVDRAG count 4 selected 0,1,2,3 focused 3",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_told_in_order(&told, &expected, &context);
    assert!(context.contains("guest exited with status 0x00000000"), "{context}");
}
