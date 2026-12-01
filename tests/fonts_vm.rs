//! Text in the fonts Windows programs ask for by name: FONTS.EXE (built
//! from scripts/guests/fonts.c by scripts/build-graphics-guests.sh) draws a
//! line in each (Calibri, Cambria, Segoe UI, Consolas, Symbol, Wingdings,
//! MS Gothic, SimSun, Malgun Gothic, Segoe UI Emoji...) as TrueType glyphs
//! and ends with the number of characters no font had a glyph for. With
//! OTW's set of fonts (scripts/fetch-fonts.py, in target/fonts) every
//! character has one, and every line draws.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    session::Session,
    vm::Vm,
    win32::{GuestMessage, SharedState},
};

const FONTS_EXE: &[u8] = include_bytes!("../binaries/guests/FONTS.EXE");
const WM_CLOSE: u32 = 0x0010;

#[test]
#[ignore = "needs the fonts scripts/fetch-fonts.py downloads; `make test-real`"]
fn every_line_draws_in_the_font_standing_in() {
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/fonts"));
    if !fonts.join("LICENSES/FONTS.TXT").is_file() {
        eprintln!("skipping: no fonts in {} (scripts/fetch-fonts.py)", fonts.display());
        return;
    }
    // The fonts folder is read once, at the first font asked for: this
    // test is alone in its process.
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    let session = Session::new();
    let load = move |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(FONTS_EXE.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![("FONTS.EXE".to_string(), image)], shared, "FONTS.EXE".to_string()).map_err(|e| e.to_string())
    };
    let pid = session.spawn("FONTS.EXE", (1024, 768), load).unwrap();
    for _ in 0..8 {
        session.run_programs();
    }
    let program = session.program(pid).expect("FONTS.EXE runs");
    let hwnd = {
        let shared = program.shared.borrow();
        let window = shared.gui.windows.iter().find(|w| w.title == "Fonts").expect("its window");
        let surface = shared.gdi.surfaces.get(&window.hwnd).expect("the window's surface");
        // The client area's origin in the window's surface.
        let (_, ox, oy, _) = otw_vm::win32::user::dc_geometry(&shared.gui, window.hwnd, true).expect("its client area");
        // Each line (28 pixels apart from y 8, a 20-pixel em) has dark
        // pixels: its glyphs drew.
        let width = surface.width as usize;
        for line in 0..22 {
            let top = oy as usize + 8 + line * 28;
            let dark = (top..top + 26)
                .flat_map(|y| (ox as usize..width).map(move |x| (x, y)))
                .filter(|&(x, y)| surface.pixels.get(y * width + x).is_some_and(|&p| (p >> 16 & 0xFF) < 0x80 && (p >> 8 & 0xFF) < 0x80 && (p & 0xFF) < 0x80))
                .count();
            assert!(dark > 30, "line {line}: {dark} dark pixels");
        }
        window.hwnd
    };
    program.shared.borrow_mut().gui.enqueue(GuestMessage { hwnd, message: WM_CLOSE, wparam: 0, lparam: 0 });
    for _ in 0..8 {
        session.run_programs();
    }
    let exits = session.take_exits();
    assert_eq!(exits.len(), 1, "FONTS.EXE ended");
    assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0), "characters without a glyph");
}
