//! A .NET 8 WPF program (OtwWpf, scripts/guests/dotnet/wpf) on the
//! runner (#58): CoreCLR, WPF's native libraries (wpfgfx_cor3 on its
//! software renderer, DirectWriteForwarder over OTW's DirectWrite) and its
//! first window: a TextBlock, shapes and a button. The program writes what
//! happened to a report file.
//!
//! Every piece of WPF text goes through DirectWrite's text analyzer
//! (#439): with it, the program's text is measured, its layout ends and
//! its window is shown; Escape closes it, and the program ends with
//! Main's 0 (#459: CoreCLR's finalizer thread, once out of the exception
//! handler it had caught an exception from, comes off the CPU, so the
//! main thread under it gets its answer). Its render thread draws the
//! window's content in software and presents it with BitBlt from a DIB
//! section: the test checks the screenshot for the canvas, the shapes,
//! the text and the button where the program reports them (#462).
//! It takes input: a click on the button and then Space (the button has
//! the focus) each run its Click handler, which redraws the label as
//! "Clicks: 1" and "Clicks: 2" (#58: the focus change the click makes
//! used to throw out of AutomationPeer, #457). Keys typed after a click
//! in its text box go there.
//!
//! The program is self-contained (it carries Microsoft's .NET runtime), so
//! it is built, not kept in the repository: scripts/build-dotnet-guests.sh
//! puts it in target/dotnet (or name the folder with OTW_DOTNET_GUESTS).
//! Without it and without a .NET SDK to build it, the test says "skipping"
//! and passes.

#[path = "common/test_dir.rs"]
mod test_dir;

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const APP: &str = "OtwWpf";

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

#[test]
#[ignore = "runs a .NET 8 WPF program (CoreCLR's JIT under the emulator): slow; `make test-real`"]
fn a_wpf_program_measures_its_text_draws_its_window_and_closes_on_escape() {
    let Some(folder) = program_folder() else {
        return;
    };
    std::env::set_var("OTW_STUB_MISSING", "1");
    let drive = test_dir::TestDir::new("dotnet-wpf");
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    copy_folder(&folder, &drive.join(APP));
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_IDLE_EXIT", "60");
    // The window titled "OTW WPF" at (40, 40): its screenshot; a click
    // on its button, (104, 222) on the screen (the button's middle, as
    // the report says below), a screenshot; Space, now that the button
    // has the keyboard focus, presses it again, a screenshot; Escape
    // closes the window. The screenshots go to the test's own folder in
    // target/, kept for a look afterwards. Each screenshot waits for what
    // it is taken for, not a fixed time (#476): the canvas's red, blue
    // and lime shapes drawn; the label's digit, (224, 216) to (232, 227),
    // changed since the last screenshot; "abc", from (299, 217), in the
    // text box (more pixels than its caret).
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let shot = shots.join("dotnet-wpf.ppm");
    let clicked = shots.join("dotnet-wpf-clicked.ppm");
    let spaced = shots.join("dotnet-wpf-space.ppm");
    let typed = shots.join("dotnet-wpf-typed.ppm");
    // A step out of time ends the script there (OTW_INPUT_FAIL_FAST, #745):
    // its screenshots are taken at once, its keys dropped. The program
    // ends only through the last of them (Escape closes its window), so
    // the runner writes the step to `failed` (OTW_INPUT_FAIL_FILE) and
    // the test fails as soon as it is there, naming it, rather than
    // waiting out the 900 s it gives the program to end (#758).
    let failed = shots.join("dotnet-wpf-failed.txt");
    for path in [&shot, &clicked, &spaced, &typed, &failed] {
        let _ = fs::remove_file(path);
    }
    std::env::set_var("OTW_INPUT_FAIL_FAST", "1");
    std::env::set_var("OTW_INPUT_FAIL_FILE", &failed);
    std::env::set_var(
        "OTW_INPUT",
        format!(
            "f OTW 300; p 40 40 400 260 FF0000 4800 300; p 40 40 400 260 0000FF 3000 300; p 40 40 400 260 00FF00 2000 300; s {}; \
             m 104 222; d; u; c 220 214 16 16 30 300; s {}; k 32 #32; c 220 214 16 16 30 300; s {}; \
             m 354 224; d; u; t 2; k 65 a; k 66 b; k 67 c; c 296 214 60 16 60 300; s {}; k 27; t 30",
            shot.display(),
            clicked.display(),
            spaced.display(),
            typed.display()
        ),
    );
    // The program runs on a thread of its own, so that a run that never
    // ends fails the test in time rather than holding it: after its
    // window has closed, CoreCLR's shutdown used to wait for good (its
    // finalizer thread, left inside an exception handler's callback level
    // after a catch, could not come off the CPU, #459).
    let program = format!("C:\\{APP}\\{APP}.exe");
    let (exited, exit) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        NestedLauncher::new().install(&shared);
        let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\" C:\\TEMP\\report.txt").as_bytes(), shared).unwrap();
        let _ = exited.send(vm.run().map(|e| e.exit_code).map_err(|e| format!("{e:?}")));
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(900);
    let exit = loop {
        match exit.recv_timeout(std::time::Duration::from_millis(250)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {}
            other => break other,
        }
        if let Ok(step) = fs::read_to_string(&failed) {
            let report = fs::read_to_string(drive.join("TEMP/report.txt")).unwrap_or_default();
            panic!("the script's step `{}` ran out of time: the script ended there (OTW_INPUT_FAIL_FAST) and the program, which ends only through its last keys, was not waited for; screenshots in {}\nreport:\n{report}", step.trim(), shots.display());
        }
    };
    let report = fs::read_to_string(drive.join("TEMP/report.txt")).unwrap_or_default();
    eprintln!("report:\n{report}");
    // It ends on its own once its window has closed, with Main's 0.
    assert_eq!(exit, Ok(Ok(0)), "the program's end\n{report}");
    // Past DirectWrite's text analyzer (#439): no NotImplementedException
    // out of Itemize, GetGlyphs or GetGlyphPlacements.
    assert!(!report.contains("NotImplementedException"), "{report}");
    let lines: Vec<&str> = report.lines().collect();
    for expected in ["started", "window", "shown", "closed"] {
        assert!(lines.contains(&expected), "{expected:?} in {report}");
    }
    // The program logs each exception its dispatcher meets and goes on:
    // none (#457, #466: UIAutomationCore's reserved values for
    // AutomationPeer and the COM context .NET wraps them in; #460:
    // SetMessageExtraInfo for the dispatcher's queue).
    assert!(!lines.iter().any(|l| l.starts_with("exception")), "{report}");
    // Its title, as GetWindowTextW reads it (#461: it was "???").
    assert!(lines.contains(&"title OTW WPF"), "{report}");
    // Where each element is and its size (x, y, width, height): the text
    // blocks measured, so laid out at their text's size.
    let place = |name: &str| -> [i32; 4] {
        let line = lines.iter().find(|l| l.split(' ').next() == Some(name)).unwrap_or_else(|| panic!("{name} in {report}"));
        line.split(' ').skip(1).map(|n| n.parse().unwrap()).collect::<Vec<i32>>().try_into().unwrap()
    };
    // "Hello from WPF" at 24 DIPs, "Clicks: 0" at 16: a line of text each.
    let [_, _, width, height] = place("text");
    assert!((120..260).contains(&width) && (24..40).contains(&height), "{:?}", place("text"));
    let [_, _, width, height] = place("label");
    assert!((40..100).contains(&width) && (16..28).contains(&height), "{:?}", place("label"));
    // The canvas's children where the program put them: (40, 40) plus the
    // frame, plus their Canvas.Left and Top.
    let [cx, cy, ..] = place("canvas");
    assert_eq!(place("rectangle"), [cx + 10, cy + 60, 80, 60]);
    assert_eq!(place("button"), [cx + 10, cy + 145, 100, 30]);
    // The script clicked the button's middle: its Click handler ran, and
    // Space with the focus on the button (the click gave it) ran it again.
    let [bx, by, bw, bh] = place("button");
    assert_eq!((bx + bw / 2, by + bh / 2), (104, 222), "where the script clicks");
    let clicks: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("click")).collect();
    assert_eq!(clicks, ["click 1", "click 2"], "{report}");
    // A click in the text box gave it the focus and the keys typed "abc"
    // there (WM_CHAR, from TranslateMessage).
    assert!(lines.contains(&"typed abc"), "{report}");

    // What WPF drew (its software renderer, presented with BitBlt): the
    // white canvas, the red rectangle, the blue ellipse and the lime
    // triangle where the program put them, the text in black, the button.
    let (width, pixels) = read_ppm(&shot);
    let at = |x: i32, y: i32| pixels[y as usize * width + x as usize];
    let near = |what: &str, x: i32, y: i32, want: u32| {
        let got = at(x, y);
        let ok = (0..3).all(|i| ((got >> (8 * i) & 0xFF) as i32 - (want >> (8 * i) & 0xFF) as i32).abs() <= 8);
        assert!(ok, "{what}: ({x}, {y}) is {got:06x}, not {want:06x}");
    };
    let [cx, cy, cw, ch] = place("canvas");
    near("canvas", cx + cw - 20, cy + ch - 20, 0xFFFFFF);
    near("canvas", cx + 300, cy + 10, 0xFFFFFF);
    let [rx, ry, rw, rh] = place("rectangle");
    near("rectangle", rx + rw / 2, ry + rh / 2, 0xFF0000);
    near("rectangle's corner", rx + 1, ry + 1, 0xFF0000);
    let [ex, ey, ew, eh] = place("ellipse");
    near("ellipse", ex + ew / 2, ey + eh / 2, 0x0000FF);
    near("outside the ellipse", ex + 2, ey + 2, 0xFFFFFF);
    // The triangle (250, 60), (290, 120), (210, 120) on the canvas.
    near("triangle", cx + 250, cy + 110, 0x00FF00);
    near("beside the triangle", cx + 215, cy + 65, 0xFFFFFF);
    let dark = |[x, y, w, h]: [i32; 4]| (y..y + h).flat_map(|y| (x..x + w).map(move |x| (x, y))).filter(|&(x, y)| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x60)).count();
    let ink = dark(place("text"));
    assert!(ink > 150, "{ink} dark pixels of \"Hello from WPF\"");
    let ink = dark(place("label"));
    assert!(ink > 40, "{ink} dark pixels of \"Clicks: N\"");
    // The button: its face not the canvas's white, its caption dark.
    assert_ne!(at(bx + 5, by + bh / 2), 0xFFFFFF, "the button's face");
    assert!(dark([bx + 10, by + 5, bw - 20, bh - 10]) > 20, "the button's caption");

    // The label after the click and after Space: "Clicks: 1", "Clicks: 2"
    // drawn over "Clicks: 0". "Clicks: " stays as it was, the digit is
    // new each time.
    let [lx, ly, lw, lh] = place("label");
    let ink = |pixels: &[u32]| -> Vec<(i32, i32)> {
        (ly..ly + lh).flat_map(|y| (lx..lx + lw + 10).map(move |x| (x, y))).filter(|&(x, y)| (0..3).all(|i| pixels[y as usize * width + x as usize] >> (8 * i) & 0xFF < 0x60)).collect()
    };
    let digit = lx + lw - 10;
    let split = |ink: Vec<(i32, i32)>| -> (Vec<(i32, i32)>, Vec<(i32, i32)>) { ink.into_iter().partition(|&(x, _)| x < digit) };
    let (words, zero) = split(ink(&pixels));
    for (shot, what) in [(&clicked, "after the click"), (&spaced, "after Space")] {
        let (_, after) = read_ppm(shot);
        let (words_after, digit_after) = split(ink(&after));
        assert_eq!(words_after, words, "\"Clicks: \" {what}");
        assert!(digit_after.len() > 10, "a digit {what}");
        assert_ne!(digit_after, zero, "the digit {what} is not 0's");
        // The rest of the window is as it was: the rectangle.
        assert_eq!(after[(ry + rh / 2) as usize * width + (rx + rw / 2) as usize], 0xFF0000, "{what}");
    }
    let (_, one) = split(ink(&read_ppm(&clicked).1));
    let (_, two) = split(ink(&read_ppm(&spaced).1));
    assert_ne!(one, two, "\"Clicks: 2\" after Space");
    // The text box: empty at first, "abc" in it once typed.
    let [tx, ty, tw, th] = place("box");
    let letters = |pixels: &[u32]| (ty + 4..ty + th - 4).flat_map(|y| (tx + 4..tx + tw - 4).map(move |x| (x, y))).filter(|&(x, y)| (0..3).all(|i| pixels[y as usize * width + x as usize] >> (8 * i) & 0xFF < 0x60)).count();
    assert_eq!(letters(&pixels), 0, "the empty text box");
    let ink = letters(&read_ppm(&typed).1);
    assert!(ink > 15, "{ink} dark pixels of \"abc\" in the text box");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
