//! OLE drag and drop inside a Qt program (#516): text selected in
//! NotepadNext (64-bit Qt 6) and dragged with the mouse moves.
//!
//! Qt starts the drag with DoDragDrop (its own IDropSource and
//! IDataObject) from the editor's mouse move, and takes the drop with the
//! IDropTarget it registered for its window (RegisterDragDrop): OTW's drag
//! loop follows the scripted mouse, asks the source QueryContinueDrag and
//! GiveFeedback, tells the target DragEnter, DragOver and Drop, and Qt
//! moves the text.
//!
//! Neither installer is distributed with OTW. Put `vc_redist.x64.exe` and
//! `NotepadNext-v0.14-Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test. `OTW_NOTEPADNEXT_DRIVE` keeps the
//! installed drive between runs; `OTW_DRAG_SHOTS` names a folder for
//! screenshots before and after the drag.

#[path = "common/stubs.rs"]
mod stubs;
#[path = "common/notepadnext.rs"]
mod notepadnext;

use std::{cell::RefCell, fs, rc::Rc};

use notepadnext::PROGRAM;

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::clipboard::{ClipFormat, CF_UNICODETEXT},
    win32::SharedState,
};

/// Where the scripted mouse presses (on "hello", selected) and lets go
/// (after "world"), as `x,y` (`OTW_DRAG_FROM`, `OTW_DRAG_TO` override).
fn point(name: &str, default: (i32, i32)) -> (i32, i32) {
    std::env::var(name)
        .ok()
        .and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))))
        .unwrap_or(default)
}

#[test]
#[ignore = "runs real installers and NotepadNext; `make test-real`"]
fn notepadnext_moves_text_dragged_with_the_mouse() {
    let _stubs = stubs::Watch::start();
    let Some((drive, kept)) = notepadnext::installed("drag") else {
        return;
    };
    let shots = std::env::var("OTW_DRAG_SHOTS").ok();
    let shot = |name: &str| shots.as_ref().map(|dir| format!("s {dir}/{name}.ppm; ")).unwrap_or_default();
    let from = point("OTW_DRAG_FROM", (70, 105));
    let to = point("OTW_DRAG_TO", (135, 105));
    // "hello world", Home, Ctrl+Shift+Right selects "hello "; press on it,
    // move past the drag distance and on to the end of the line, let go;
    // then select everything and copy it, to read the text back.
    std::env::set_var("OTW_IDLE_EXIT", "20");
    let typing = "k 0x48 h; k 0x45 e; k 0x4C l; k 0x4C l; k 0x4F o; k 0x20 #32; k 0x57 w; k 0x4F o; k 0x52 r; k 0x4C l; k 0x44 d";
    let script = format!(
        "f New 120; t 10; {typing}; t 1; k 0x24; kd 0x11; kd 0x10; k 0x27; ku 0x10; ku 0x11; t 1; {}m {} {}; d; m {} {}; m {} {}; m {} {}; t 1; m {} {}; t 1; u; t 2; {}kd 0x11; k 0x41 #1; t 1; k 0x43 #3; ku 0x11; t 3",
        shot("before"),
        from.0,
        from.1,
        from.0 + 6,
        from.1,
        from.0 + 20,
        from.1 + 1,
        to.0 - 10,
        to.1,
        to.0,
        to.1,
        shot("after"),
    );
    std::env::set_var("OTW_INPUT", script);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(PROGRAM.as_bytes(), format!("\"{PROGRAM}\"").as_bytes(), shared.clone()).unwrap();
    let _ = vm.run().expect("it exits cleanly");
    std::env::remove_var("OTW_IDLE_EXIT");

    let state = shared.borrow();
    let text = state
        .clipboard
        .entries
        .iter()
        .find(|(f, _)| *f == ClipFormat::Standard(CF_UNICODETEXT))
        .map(|(_, b)| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect::<Vec<_>>()));
    assert_eq!(text.as_deref(), Some("worldhello "), "\"hello \" dragged after \"world\"");
    drop(state);
    if !kept {
        let _ = fs::remove_dir_all(&drive);
    }
}
