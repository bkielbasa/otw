//! The flat GDI+ API as System.Drawing (WinForms) calls it: GDIP.EXE and
//! GDIP32.EXE (built from scripts/guests/gdip.c by
//! scripts/build-gdiplus-guests.sh) draw on GDI+ bitmaps and check the
//! pixels themselves (images loaded from files and streams, LockBits,
//! saving; text; paths; regions; transforms; pens; brushes;
//! antialiasing), then paint a scene in a window through a Graphics made
//! from its DC. The test compares the window's pixels with the scene and
//! ends the program: its exit code is 0 when every check passed, else 100
//! times the first failed check plus the number failed (#56).

#[path = "common/drive.rs"]
mod drive;

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    session::Session,
    vm::Vm,
    win32::{GuestMessage, SharedState},
};

const GDIP_EXE: &[u8] = include_bytes!("../binaries/guests/GDIP.EXE");
const GDIP32_EXE: &[u8] = include_bytes!("../binaries/guests/GDIP32.EXE");
const WM_CLOSE: u32 = 0x0010;

fn run(name: &'static str, exe: &'static [u8]) {
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    // The programs write and read files in C:\TEMP. Without a drive C: of
    // its own that is ~/.otw/C/TEMP, which every other run on the machine
    // (another checkout's tests, another job slot) shares (#180). Both
    // tests of this process share this one: GDIP.EXE and GDIP32.EXE name
    // their files apart.
    drive::own("gdiplus");
    let session = Session::new();
    let load = move |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(exe.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![(name.to_string(), image)], shared, name.to_string()).map_err(|e| e.to_string())
    };
    let pid = session.spawn(name, (1024, 768), load).unwrap();
    for _ in 0..8 {
        session.run_programs();
    }
    let Some(program) = session.program(pid) else {
        let exits = session.take_exits();
        panic!("{name} ended before its window was checked: {:?}", exits.iter().map(|e| e.result.as_ref().map(|r| r.exit_code)).collect::<Vec<_>>());
    };
    let hwnd = {
        let shared = program.shared.borrow();
        let window = shared.gui.windows.iter().find(|w| w.title == "GDI+").expect("its window");
        let surface = shared.gdi.surfaces.get(&window.hwnd).expect("the window's surface");
        let (_, ox, oy, _) = otw_vm::win32::user::dc_geometry(&shared.gui, window.hwnd, true).expect("its client area");
        let width = surface.width as usize;
        let at = |x: i32, y: i32| surface.pixels[(oy + y) as usize * width + (ox + x) as usize] & 0xFF_FFFF;
        let near = |x: i32, y: i32, want: u32, tolerance: i32| {
            let got = at(x, y);
            let ok = (0..3).all(|i| ((got >> (8 * i) & 0xFF) as i32 - (want >> (8 * i) & 0xFF) as i32).abs() <= tolerance);
            assert!(ok, "{name}: ({x}, {y}) is {got:06x}, not {want:06x}");
        };
        // The red rectangle, crisp.
        near(10, 10, 0xFF0000, 0);
        near(89, 69, 0xFF0000, 0);
        near(90, 40, 0xFFFFFF, 0);
        // The ellipse: filled inside, the bounding box's corner white, a
        // blended pixel on its edge.
        near(150, 40, 0x0000FF, 0);
        near(112, 12, 0xFFFFFF, 0);
        let edge = at(150, 10);
        assert!(edge != 0xFFFFFF && edge != 0x0000FF, "{name}: the ellipse's top edge is blended ({edge:06x})");
        // The gradient, left to right.
        near(10, 100, 0xFF0000, 6);
        near(189, 100, 0x0000FF, 6);
        near(100, 100, 0x7F007F, 8);
        // The picture, four times: 32-pixel quadrants.
        near(12, 132, 0xFF0000, 0);
        near(41, 132, 0xFF0000, 0);
        near(42, 132, 0x00FF00, 0);
        near(60, 140, 0x00FF00, 0);
        near(20, 180, 0x0000FF, 0);
        near(60, 180, 0xFFFFFF, 0);
        // The text: dark pixels in its box, none outside.
        let dark = |x: i32, y: i32| (0..3).all(|i| at(x, y) >> (8 * i) & 0xFF < 0x60);
        let ink = (130..170).flat_map(|y| (100..180).map(move |x| (x, y))).filter(|&(x, y)| dark(x, y)).count();
        assert!(ink > 100, "{name}: {ink} dark pixels of \"OTW\"");
        // The turned square: a diamond about (260, 50).
        near(260, 50, 0x00FF00, 0);
        near(260, 14, 0x00FF00, 0);
        near(224, 50, 0x00FF00, 0);
        near(226, 16, 0xFFFFFF, 0);
        near(294, 84, 0xFFFFFF, 0);
        // The hatch in the circle: black lines on yellow, white outside.
        let (mut black, mut yellow) = (0, 0);
        for y in 130..170 {
            for x in 240..280 {
                match at(x, y) {
                    0x000000 => black += 1,
                    0xFFFF00 => yellow += 1,
                    other => panic!("{name}: ({x}, {y}) in the hatch is {other:06x}"),
                }
            }
        }
        assert!(black > 300 && yellow > 1000, "{name}: hatch {black} black, {yellow} yellow");
        near(224, 114, 0xFFFFFF, 0);
        near(296, 186, 0xFFFFFF, 0);
        window.hwnd
    };
    program.shared.borrow_mut().gui.enqueue(GuestMessage { hwnd, message: WM_CLOSE, wparam: 0, lparam: 0 });
    for _ in 0..8 {
        session.run_programs();
    }
    let exits = session.take_exits();
    assert_eq!(exits.len(), 1, "{name} ended");
    assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0), "{name}: 100 * first failed check + failed checks");
}

#[test]
#[ignore = "runs a guest program through the whole GDI+ path: slow; `make test-real`"]
fn gdiplus_draws_like_windows_64_bit() {
    run("GDIP.EXE", GDIP_EXE);
}

#[test]
#[ignore = "runs a guest program through the whole GDI+ path: slow; `make test-real`"]
fn gdiplus_draws_like_windows_32_bit() {
    run("GDIP32.EXE", GDIP32_EXE);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
