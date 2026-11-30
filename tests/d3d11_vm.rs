//! Direct3D 11 on the software device: D3D11TRI.EXE (64-bit), built from
//! scripts/guests/d3d11tri.c with mingw-w64's d3d11.h by
//! scripts/build-graphics-guests.sh, creates a device and a swap chain
//! and draws a frame (Draw, DrawIndexed, a texture, the depth test, a
//! dynamic constant buffer). It checks the frame through a staging copy
//! itself and ends with the number of checks that failed; here the frame
//! Present showed is looked for in the window.

use std::{cell::RefCell, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    session::Session,
    vm::Vm,
    win32::{GuestMessage, SharedState},
};

const D3D11TRI_EXE: &[u8] = include_bytes!("../binaries/guests/D3D11TRI.EXE");

const WM_CLOSE: u32 = 0x0010;

#[test]
fn a_direct3d_11_program_draws_into_its_window() {
    let name = "D3D11TRI.EXE";
    let session = Session::new();
    let load = move |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(D3D11TRI_EXE.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![(name.to_string(), image)], shared, name.to_string()).map_err(|e| e.to_string())
    };
    let pid = session.spawn(name, (1024, 700), load).unwrap();
    for _ in 0..8 {
        session.run_programs();
    }
    let program = session.program(pid).unwrap_or_else(|| {
        let codes: Vec<Option<u32>> = session.take_exits().iter().map(|e| e.result.as_ref().ok().map(|r| r.exit_code)).collect();
        panic!("{name} is not running: ended with {codes:?}")
    });
    let hwnd = {
        let shared = program.shared.borrow();
        let window = shared.gui.windows.iter().find(|w| w.title == "Direct3D 11 test").expect("its window");
        let hwnd = window.hwnd;
        let surface = shared.gdi.surfaces.get(&hwnd).expect("the window's surface");
        let count = |rgb: u32| surface.pixels.iter().filter(|&&p| p == rgb).count();
        for (what, rgb) in [("clear", 0x00_0080), ("red", 0xFF_0000), ("blue", 0x00_00FF), ("white", 0xFF_FFFF), ("magenta", 0xFF_00FF), ("green", 0x00_FF00)] {
            if count(rgb) <= 20 {
                let mut colours: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
                for &p in &surface.pixels {
                    *colours.entry(p).or_default() += 1;
                }
                let mut top: Vec<(u32, usize)> = colours.into_iter().collect();
                top.sort_by(|a, b| b.1.cmp(&a.1));
                panic!("{name}: {what} ({rgb:06x}) in the window: {}; the most common colours: {:06x?}", count(rgb), &top[..top.len().min(12)]);
            }
        }
        hwnd
    };
    program.shared.borrow_mut().gui.enqueue(GuestMessage { hwnd, message: WM_CLOSE, wparam: 0, lparam: 0 });
    for _ in 0..8 {
        session.run_programs();
    }
    let exits = session.take_exits();
    assert_eq!(exits.len(), 1, "{name} ended");
    // Its own checks of the frame: none failed.
    assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0), "{name}");
}
