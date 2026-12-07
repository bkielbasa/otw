//! Direct3D 11 on the software device, 64-bit and 32-bit programs built
//! with mingw-w64's d3d11.h by scripts/build-graphics-guests.sh:
//!
//! - D3D11TRI.EXE and D3D11TRI32.EXE (scripts/guests/d3d11tri.c) create a
//!   device and a swap chain and draw a frame (Draw, DrawIndexed, a
//!   texture, the depth test, a dynamic constant buffer);
//! - D3D11GS.EXE and D3D11GS32.EXE (scripts/guests/d3d11gs.c) draw points
//!   that a geometry shader makes quads, textured from BC1, BC2, BC3, BC4,
//!   BC5 and BC7 textures whose levels each have a colour: the quads'
//!   sizes pick the levels.
//!
//! Each checks its frame through a staging copy itself and ends with the
//! number of checks that failed; here the frame Present showed is looked
//! for in the window.

use std::{cell::RefCell, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    session::Session,
    vm::Vm,
    win32::{GuestMessage, SharedState},
};

const D3D11TRI_EXE: &[u8] = include_bytes!("../binaries/guests/D3D11TRI.EXE");
const D3D11TRI32_EXE: &[u8] = include_bytes!("../binaries/guests/D3D11TRI32.EXE");
const D3D11GS_EXE: &[u8] = include_bytes!("../binaries/guests/D3D11GS.EXE");
const D3D11GS32_EXE: &[u8] = include_bytes!("../binaries/guests/D3D11GS32.EXE");

const WM_CLOSE: u32 = 0x0010;

/// Run a program, look for `colours` (name, 0xRRGGBB) in its window
/// titled `title`, close it, and expect it to end with 0.
fn run(name: &str, bytes: &'static [u8], title: &str, colours: &[(&str, u32)]) {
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
        panic!("{name} is not running: ended with {codes:?}")
    });
    let hwnd = {
        let shared = program.shared.borrow();
        let window = shared.gui.windows.iter().find(|w| w.title == title).expect("its window");
        let hwnd = window.hwnd;
        let surface = shared.gdi.surfaces.get(&hwnd).expect("the window's surface");
        let count = |rgb: u32| surface.pixels.iter().filter(|&&p| p == rgb).count();
        for &(what, rgb) in colours {
            if count(rgb) <= 8 {
                let mut seen: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
                for &p in &surface.pixels {
                    *seen.entry(p).or_default() += 1;
                }
                let mut top: Vec<(u32, usize)> = seen.into_iter().collect();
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

const TRI: &[(&str, u32)] =
    &[("clear", 0x00_0080), ("red", 0xFF_0000), ("blue", 0x00_00FF), ("white", 0xFF_FFFF), ("magenta", 0xFF_00FF), ("green", 0x00_FF00)];

/// The clear colour and BC1's levels 0 to 3 (32, 16, 8 and 4-pixel
/// quads), BC4's level 1 (red 200) and BC5's level 0 (red, no green).
const GS: &[(&str, u32)] = &[
    ("clear", 0x20_2020),
    ("level 0, red", 0xFF_0000),
    ("level 1, green", 0x00_FF00),
    ("level 2, blue", 0x00_00FF),
    ("level 3, yellow", 0xFF_FF00),
    ("BC4 level 1", 0xC8_0000),
    ("BC5 level 1", 0xC8_3700),
    ("BC7 level 0", 0xFF_0101),
];

#[test]
fn a_direct3d_11_program_draws_into_its_window() {
    run("D3D11TRI.EXE", D3D11TRI_EXE, "Direct3D 11 test", TRI);
}

#[test]
fn a_32_bit_direct3d_11_program_draws_into_its_window() {
    run("D3D11TRI32.EXE", D3D11TRI32_EXE, "Direct3D 11 test", TRI);
}

#[test]
fn a_geometry_shader_draws_quads_of_compressed_mipmapped_textures() {
    run("D3D11GS.EXE", D3D11GS_EXE, "Direct3D 11 geometry shader test", GS);
}

#[test]
fn a_32_bit_program_draws_with_a_geometry_shader_too() {
    run("D3D11GS32.EXE", D3D11GS32_EXE, "Direct3D 11 geometry shader test", GS);
}
