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
