//! OpenGL on the software rasterizer: GLTRI.EXE (64-bit) and GLTRI32.EXE
//! (32-bit), built from scripts/guests/gltri.c by
//! scripts/build-graphics-guests.sh, set a pixel format, make a context
//! current and draw a frame (immediate mode, vertex arrays, glRectf with
//! matrices, a display list, the depth test). They check the frame with
//! glReadPixels themselves and end with the number of checks that failed;
//! here the frame SwapBuffers showed is looked for in the window.

use std::{cell::RefCell, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    session::Session,
    vm::Vm,
    win32::{GuestMessage, SharedState},
};

const GLTRI_EXE: &[u8] = include_bytes!("../binaries/guests/GLTRI.EXE");
const GLTRI32_EXE: &[u8] = include_bytes!("../binaries/guests/GLTRI32.EXE");

const WM_CLOSE: u32 = 0x0010;

fn run(name: &str, bytes: &'static [u8]) {
    let session = Session::new();
    let file = name.to_string();
    let load = move |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(bytes.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![(file.clone(), image)], shared, file.clone()).map_err(|e| e.to_string())
    };
    let pid = session.spawn(name, (1024, 700), load).unwrap();
    for _ in 0..8 {
        session.run_programs();
    }
    let program = session.program(pid).unwrap_or_else(|| {
        let codes: Vec<Option<u32>> = session.take_exits().iter().map(|e| e.result.as_ref().ok().map(|r| r.exit_code)).collect();
        panic!("{name} is not running: ended with {codes:x?}")
    });
    let hwnd = {
        let shared = program.shared.borrow();
        let window = shared.gui.windows.iter().find(|w| w.title == "OpenGL test").expect("its window");
        let hwnd = window.hwnd;
        let surface = shared.gdi.surfaces.get(&hwnd).expect("the window's surface");
        let count = |rgb: u32| surface.pixels.iter().filter(|&&p| p == rgb).count();
        // The frame is in the window: the clear colour, the squares.
        for (what, rgb) in [("clear", 0x00_0080), ("yellow", 0xFF_FF00), ("white", 0xFF_FFFF), ("magenta", 0xFF_00FF), ("green", 0x00_FF00)] {
            assert!(count(rgb) > 20, "{name}: {what} ({rgb:06x}) in the window: {}", count(rgb));
        }
        hwnd
    };
    program.shared.borrow_mut().gui.enqueue(GuestMessage { hwnd, message: WM_CLOSE, wparam: 0, lparam: 0 });
    for _ in 0..8 {
        session.run_programs();
    }
    let exits = session.take_exits();
    assert_eq!(exits.len(), 1, "{name} ended");
    // Its own checks of the frame (glReadPixels): none failed.
    assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0), "{name}");
}

#[test]
fn opengl_programs_draw_into_their_windows() {
    run("GLTRI.EXE", GLTRI_EXE);
    run("GLTRI32.EXE", GLTRI32_EXE);
}
