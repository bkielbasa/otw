//! ILSpy 9.1, a real open-source WPF program for .NET 8, on the runner
//! (#58). Its manifest names comctl32 6, so it is themed (#480): WPF asks
//! IsThemeActive and GetCurrentThemeName, is told Windows 10's Aero, and
//! takes its Aero2 styles (the checks below hold for them as for the
//! classic ones).
//!
//! The asset: ILSpy's own self-contained release for win-x64 (it carries
//! Microsoft's .NET 8 runtime and the Windows Desktop runtime with WPF),
//! `ILSpy_selfcontained_9.1.0.7988-x64.zip` from
//! https://github.com/icsharpcode/ILSpy/releases/tag/v9.1, SHA-256
//! 7685c297d4bd51630592c17d0341c4823b85771e7c0404b6a104e9644bbc650c.
//! It is not kept in the repository: put it in `binaries/apps/` (on the
//! build hosts, `~/otw-assets/installers`). Without it the test says
//! "skipping" and passes.

#[path = "common/test_dir.rs"]
mod test_dir;

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const ZIP: &str = "ILSpy_selfcontained_9.1.0.7988-x64.zip";

fn package() -> Option<PathBuf> {
    let zip = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries/apps").join(ZIP);
    if zip.is_file() {
        Some(zip)
    } else {
        eprintln!("skipping: {ZIP} is not in binaries/apps");
        None
    }
}

fn u16_at(data: &[u8], at: usize) -> usize {
    u16::from_le_bytes([data[at], data[at + 1]]) as usize
}

fn u32_at(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize
}

/// Unpack a ZIP file (stored or deflated entries) into `dir`, folders
/// kept.
fn unzip(zip: &[u8], dir: &Path) {
    let end = (0..=zip.len() - 22).rev().find(|&i| zip[i..i + 4] == [0x50, 0x4B, 0x05, 0x06]).expect("a ZIP file");
    let entries = u16_at(zip, end + 10);
    let mut at = u32_at(zip, end + 16);
    for _ in 0..entries {
        let method = u16_at(zip, at + 10);
        let compressed = u32_at(zip, at + 20);
        let name_length = u16_at(zip, at + 28);
        let skip = u16_at(zip, at + 30) + u16_at(zip, at + 32);
        let local = u32_at(zip, at + 42);
        let name = String::from_utf8_lossy(&zip[at + 46..at + 46 + name_length]).into_owned();
        at += 46 + name_length + skip;
        let target = dir.join(&name);
        if name.ends_with('/') {
            fs::create_dir_all(&target).unwrap();
            continue;
        }
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let start = local + 30 + u16_at(zip, local + 26) + u16_at(zip, local + 28);
        let data = &zip[start..start + compressed];
        let bytes = if method == 8 { otw_vm::win32::cab::inflate(data).expect("deflate data") } else { data.to_vec() };
        fs::write(target, bytes).unwrap();
    }
}

/// A screenshot: its width and pixels (0xRRGGBB).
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

/// The pixels of a screenshot in a rectangle `[x, y, w, h]`.
fn area((width, pixels): &(usize, Vec<u32>), [x, y, w, h]: [usize; 4]) -> Vec<u32> {
    (y..y + h).flat_map(|row| (x..x + w).map(move |column| row * width + column)).map(|i| pixels[i]).collect()
}

fn count(pixels: &[u32], test: impl Fn(u32) -> bool) -> usize {
    pixels.iter().filter(|&&p| test(p)).count()
}

fn changed(a: &[u32], b: &[u32]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

fn brightness(p: u32) -> u32 {
    (p >> 16 & 0xFF) + (p >> 8 & 0xFF) + (p & 0xFF)
}

/// The tree's selection (WPF's highlight, #3399FF).
const SELECTED: u32 = 0x3399FF;
const DESKTOP: u32 = 0x008080;

#[test]
#[ignore = "runs ILSpy, a real .NET 8 WPF program (CoreCLR's JIT under the emulator): slow; `make test-real`"]
fn ilspy_opens_its_main_window_and_takes_input() {
    let Some(zip) = package() else {
        return;
    };
    std::env::set_var("OTW_STUB_MISSING", "1");
    let drive = test_dir::TestDir::new("dotnet-ilspy");
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    unzip(&fs::read(zip).unwrap(), &drive.join("ILSpy"));
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let shots = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let shot = |name: &str| shots.join(format!("ilspy-{name}.ppm"));
    // The window is at (10, 10), 750 by 550 (ILSpy's first start). Its
    // frame is Windows' 8 with a caption of 23 (#896, measured on Windows
    // Server 2022 and 2025, windows-oracle run 50521084241), so its
    // client area, where every point below is, starts at (18, 41), and
    // of the frame only the top and the one pixel next to the client area
    // show: the desktop shows through the left, right and bottom 7 (#1070:
    // the points were 4 to the left and up before, at OTW's old frame of
    // 4). Its assembly list is the runtime's eight assemblies,
    // System.Private.Uri second, System.Linq third, WindowsBase sixth. A first click into the
    // list (on WindowsBase) only makes its pane the active one, as on
    // Windows (#467): with nothing selected yet (a first start shows the
    // About page), ILSpy 9.1's AssemblyListPane focuses itself as its pane
    // becomes active, in the middle of the row's own Focus(), so
    // ListBoxItem does not select the row. Then expand System.Linq with a
    // click on its expander, select it with a click (it is decompiled),
    // move to its first child with Down and expand that with Right. A
    // click into the text view makes its tab the active pane again; now,
    // with a node selected, ILSpy defers its focusing and one click on
    // System.Private.Uri selects it. Then open the File menu and close it
    // with Escape, and type into the search pane the toolbar's magnifier
    // opens.
    //
    // Each step waits for what its checks below look for (a screen step
    // of the script: `p` until enough pixels of a rectangle are a colour,
    // or darker than a level; `c` until enough of them differ from the
    // last screenshot), not a fixed time: on a loaded host ILSpy drew the
    // search's results and Metadata's selection after a fixed wait was
    // over (#476). A decompiled node first fades the text view out under
    // a "Decompiling..." overlay, and that change is not the code: ILSpy
    // takes the overlay away in one dispatcher operation and shows the
    // new text in a later one, a task continuation posted at the
    // Background priority the decompilation was started from, below
    // WPF's Render. So there is always a frame with the overlay gone and
    // the node's page before (About, Metadata) still in the view; on a
    // loaded host it stays long enough for a screenshot (#477; on Windows
    // too, for a frame). The script therefore waits for the decompiled
    // code itself: the Light theme's navy `assembly` keyword (#000080) of
    // an assembly's `[assembly: ...]` attributes, which neither the About
    // page nor Metadata's page has, nor any text under the overlay's pale
    // wash. After Down and Right it waits for Metadata's own page (its
    // first line, "// Metadata"; System.Linq's page starts with an empty
    // line), so the next decompilation does not start over System.Linq's
    // page still showing. The search box takes the focus in a
    // Background-priority operation too, once the search pane is active:
    // keys typed as soon as the pane showed went to the tree once (its
    // type-ahead selected "UserString Heap" for U), so the script clicks
    // into the box before it types, as a person would. Then it waits for
    // the last key's letter in the box (the `i` of "Uri", black text
    // right of "Ur"), not for any dark pixels there: the empty box shows
    // a grey watermark (#808080: red + green + blue 384) that a wait for
    // pixels darker than 450 took for the text before a key was read
    // (#492): in every traced run it passed before ILSpy had read the
    // "U". The search for "U" starts as that key is read, so the only
    // real wait left was the one for results, and "U"'s results met it:
    // under load the screenshot showed "U" and its results, "r" and "i"
    // not yet read. The File menu is a WPF popup, a layered window that
    // WPF shows first and fades in over some frames (UpdateLayeredWindow
    // at a rising alpha): the first frame already changes its place, so
    // the script also waits for the menu's own background (#F6F6F6), the
    // menu whole, before its screenshot (#2120: OTW showed the window
    // before its first picture, as Windows does not, and the screenshot
    // was now and then of the moment between the two, the menu not in
    // it). The deadlines are generous; a step out of time ends
    // the script there (OTW_INPUT_FAIL_FAST, #745): the screenshots are
    // taken at once and the checks fail, the step named in the log,
    // rather than every later step waiting out its own deadline.
    let steps: [(&str, &str); 10] = [
        ("f ILSpy 900; p 334 119 400 415 FFFFE1 124500 900; p 334 119 400 415 <300 3000 300; p 64 119 260 130 <300 1000 300; p 334 99 30 15 007ACC 200 300", "main"),
        ("m 104 211; d; u; p 29 99 55 15 007ACC 400 300", "active"),
        ("m 34 160; d; u; c 44 169 280 135 1500 300", "expand"),
        ("m 104 160; d; u; p 64 154 210 13 3399FF 1000 300; p 334 119 400 415 000080 20 600", "select"),
        ("k 40; p 84 170 55 14 3399FF 300 300; k 39; c 64 184 250 170 1500 300; p 332 119 120 14 <450 100 600", "keys"),
        ("m 504 404; d; u; p 334 99 150 15 007ACC 200 300", "editor"),
        ("m 104 143; d; u; p 29 99 55 15 007ACC 400 300; p 64 137 210 13 3399FF 1000 300; p 334 119 400 415 000080 20 600", "reselect"),
        ("m 34 45; d; u; c 19 56 275 220 10000 300; p 19 56 275 220 F6F6F6 40000 300", "menu"),
        ("k 27; c 19 56 275 220 10000 300", "closed"),
        ("m 634 74; d; u; c 332 96 420 220 20000 300; m 454 128; d; u; k 85 U; k 82 r; k 73 i; p 350 121 4 16 <300 3 300; p 334 166 400 150 <300 800 600", "search"),
    ];
    for (_, name) in steps {
        let _ = fs::remove_file(shot(name));
    }
    let script: Vec<String> = steps.iter().map(|(input, name)| format!("{input}; s {}", shot(name).display())).collect();
    // OTW_ILSPY_INPUT: another script (to look into something), the
    // checks skipped.
    let custom = std::env::var("OTW_ILSPY_INPUT").ok();
    // OTW_ILSPY_HOOK: a .NET startup hook (a DLL with a class
    // `StartupHook` and its `public static void Initialize()`), run in
    // ILSpy before its Main, to log what the program does from inside
    // (#467, #477); what it writes to C:\hook.log is kept as
    // ilspy-hook.log beside the screenshots.
    if let Some(hook) = std::env::var_os("OTW_ILSPY_HOOK") {
        fs::copy(hook, drive.join("StartupHook.dll")).unwrap();
        std::env::set_var("OTW_ENV_DOTNET_STARTUP_HOOKS", "C:\\StartupHook.dll");
    }
    if custom.is_none() {
        std::env::set_var("OTW_INPUT_FAIL_FAST", "1");
    }
    std::env::set_var("OTW_INPUT", custom.clone().unwrap_or(script.join("; ")));
    let program = "C:\\ILSpy\\ILSpy.exe".to_string();
    let (exited, exit) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        NestedLauncher::new().install(&shared);
        let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\"").as_bytes(), shared).unwrap();
        let _ = exited.send(vm.run().map(|e| e.exit_code).map_err(|e| format!("{e:?}")));
    });
    if custom.is_some() {
        eprintln!("ILSpy's end: {:?}", exit.recv());
        return;
    }
    // The program runs on (it has no end of its own): the test is done
    // when the last screenshot is there.
    let last = shot("search");
    let started = std::time::Instant::now();
    while !last.is_file() {
        if let Ok(end) = exit.try_recv() {
            panic!("ILSpy ended before the script did: {end:?}");
        }
        assert!(started.elapsed().as_secs() < 3600, "the script did not finish");
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    let _ = fs::copy(drive.join("hook.log"), shots.join("ilspy-hook.log"));
    let read = |name: &str| read_ppm(&shot(name));
    let (main, active, expand, select) = (read("main"), read("active"), read("expand"), read("select"));
    let (keys, editor, reselect) = (read("keys"), read("editor"), read("reselect"));
    let (menu, closed, search) = (read("menu"), read("closed"), read("search"));

    // The main window, drawn: its tree's text, and the about page's
    // (dark text on the Light theme's text view). What shows of it is
    // (17, 10) to (753, 553): its frame's invisible 7 at the left, right
    // and bottom are the desktop's, as on Windows (#896, #1070).
    let window = area(&main, [17, 10, 736, 543]);
    assert!(count(&window, |p| p != DESKTOP) > window.len() * 99 / 100, "the window covers its place");
    let tree = [64, 119, 260, 130];
    assert!(count(&area(&main, tree), |p| brightness(p) < 300) > 1000, "the assemblies' names");
    let text_view = [334, 119, 400, 415];
    // The Light theme fills the text view with SystemColors.InfoColor,
    // the system's tooltip colour (COLOR_INFOBK): Windows' pale yellow,
    // not OTW's dark tooltip grey (#469).
    const INFO: u32 = 0xFFFFE1;
    let about = area(&main, text_view);
    assert!(count(&about, |p| p == INFO) > about.len() * 3 / 4, "the text view's background is the system's tooltip colour");
    assert!(count(&about, |p| brightness(p) < 300) > 3000, "the about page's text");

    // A click in the list: its pane's caption takes the active colour
    // (from the About page's tab).
    const ACTIVE: u32 = 0x007ACC;
    let (caption, tab) = ([29, 99, 55, 15], [334, 99, 30, 15]);
    assert!(count(&area(&main, caption), |p| p == ACTIVE) < 50 && count(&area(&main, tab), |p| p == ACTIVE) > 200, "the About tab active");
    assert!(count(&area(&active, caption), |p| p == ACTIVE) > 400 && count(&area(&active, tab), |p| p == ACTIVE) < 50, "the Assemblies pane active");
    // A click on System.Linq's expander: its children under it.
    let children = [44, 169, 280, 135];
    assert!(changed(&area(&active, children), &area(&expand, children)) > 1500, "System.Linq's children");
    // A click on System.Linq: selected, and decompiled into the text view.
    let linq_row = [64, 154, 210, 13];
    assert!(count(&area(&expand, linq_row), |p| p == SELECTED) < 50, "nothing selected yet");
    assert!(count(&area(&select, linq_row), |p| p == SELECTED) > 1000, "System.Linq selected");
    assert!(changed(&area(&expand, text_view), &area(&select, text_view)) > 5000, "System.Linq decompiled");
    // Its code, not the overlay or the About page again (#477): the navy
    // `assembly` keyword of its attributes.
    const KEYWORD: u32 = 0x000080;
    assert!(count(&area(&select, text_view), |p| p == KEYWORD) >= 20, "System.Linq's decompiled code shown");
    // Down: its first child (Metadata) selected; Right: expanded.
    let metadata_row = [84, 170, 55, 14];
    assert!(count(&area(&keys, linq_row), |p| p == SELECTED) < 50, "System.Linq no longer selected");
    assert!(count(&area(&keys, metadata_row), |p| p == SELECTED) > 300, "Metadata selected");
    let below = [64, 184, 250, 170];
    assert!(changed(&area(&select, below), &area(&keys, below)) > 1500, "Metadata's children");
    let first_line = [332, 119, 120, 14];
    assert!(count(&area(&keys, first_line), |p| brightness(p) < 450) > 100, "Metadata's page shown");
    assert!(count(&area(&keys, text_view), |p| p == KEYWORD) < 5, "System.Linq's code gone");
    // A click into the text view: its tab active, the Assemblies pane not.
    let decompiled_tab = [334, 99, 150, 15];
    assert!(count(&area(&editor, caption), |p| p == ACTIVE) < 50 && count(&area(&editor, decompiled_tab), |p| p == ACTIVE) > 200, "the text view's tab active");
    // One click on System.Private.Uri: the pane active again, the row
    // selected and decompiled.
    let uri_row = [64, 137, 210, 13];
    assert!(count(&area(&editor, uri_row), |p| p == SELECTED) < 50, "System.Private.Uri not selected yet");
    assert!(count(&area(&reselect, caption), |p| p == ACTIVE) > 400, "the Assemblies pane active again");
    assert!(count(&area(&reselect, uri_row), |p| p == SELECTED) > 1000, "System.Private.Uri selected with one click");
    assert!(changed(&area(&editor, text_view), &area(&reselect, text_view)) > 5000, "System.Private.Uri decompiled");
    assert!(count(&area(&reselect, text_view), |p| p == KEYWORD) >= 20, "System.Private.Uri's decompiled code shown, not Metadata's page");
    // The File menu, open and closed.
    let file_menu = [19, 56, 275, 220];
    assert!(changed(&area(&reselect, file_menu), &area(&menu, file_menu)) > 10000, "the File menu open");
    // The menu faded in whole: its background, not the tree through it.
    const MENU: u32 = 0xF6F6F6;
    assert!(count(&area(&menu, file_menu), |p| p == MENU) > 40000, "the File menu opaque");
    assert!(changed(&area(&menu, file_menu), &area(&closed, file_menu)) > 10000, "the File menu closed");
    // The search pane, with what was typed found.
    let pane = [332, 96, 420, 220];
    assert!(changed(&area(&closed, pane), &area(&search, pane)) > 20000, "the search pane");
    let box_text = [336, 121, 220, 16];
    assert!(count(&area(&search, box_text), |p| brightness(p) < 450) > 20, "\"Uri\" in the search box");
    // Its last letter, black: not the watermark's grey, not "U" alone.
    let last_letter = [350, 121, 4, 16];
    assert!(count(&area(&search, last_letter), |p| brightness(p) < 300) >= 3, "the \"i\" of \"Uri\" in the search box");
    let results = [334, 166, 400, 150];
    assert!(count(&area(&search, results), |p| brightness(p) < 300) > 800, "the search's results");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too.
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
