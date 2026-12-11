//! OpenGL on the software rasterizer: GLTRI.EXE (64-bit) and GLTRI32.EXE
//! (32-bit), built from scripts/guests/gltri.c by
//! scripts/build-graphics-guests.sh, set a pixel format, make a context
//! current and draw a frame (immediate mode, vertex arrays, glRectf with
//! matrices, a display list, the depth test). They check the frame with
//! glReadPixels themselves and end with the number of checks that failed;
//! here the frame SwapBuffers showed is looked for in the window.
//!
//! GLSL2.EXE and GLSL232.EXE (glsl2.c) do the same with OpenGL 2.1: GLSL
//! shaders, a vertex buffer, a texture sampled by a shader, a back face
//! coloured by gl_BackColor (GL_VERTEX_PROGRAM_TWO_SIDE). GL33.EXE and
//! GL3332.EXE (gl33.c) make a 3.3 core-profile context with
//! wglCreateContextAttribsARB and draw with vertex array objects, an
//! element buffer, a framebuffer object rendered to and sampled, and an
//! instanced draw, then two render targets at once, cube, 3D, array,
//! float and integer textures, a shared context, queries and mip levels.
//!
//! GLFIX.EXE and GLFIX32.EXE (glfix.c) use the fixed function's stencil
//! test, fog, glTexGen, the accumulation buffer, two texture units, line
//! and polygon stipples, a logic op and glCopyPixels.
//!
//! GLPICK.EXE and GLPICK32.EXE (glpick.c) pick with glRenderMode's
//! selection, gluPickMatrix and the name stack, read feedback, and draw
//! pixel rectangles through glPixelMap's colour, index and stencil maps;
//! they clip with a user clip plane, outline triangles by their edge
//! flags and read buffer pointers back with glGetPointerv, all in a
//! window of four samples a pixel (wglChoosePixelFormatARB), and draw a
//! hidden-line outline by its polygon offset and two-sided lighting.
//! GL33 also draws into multisample buffers (a stencil buffer of four
//! samples among them) and clips by gl_ClipDistance.

#[path = "common/drive.rs"]
mod drive;

use std::{cell::RefCell, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    session::Session,
    vm::Vm,
    win32::{GuestMessage, SharedState},
};

const GLTRI_EXE: &[u8] = include_bytes!("../binaries/guests/GLTRI.EXE");
const GLTRI32_EXE: &[u8] = include_bytes!("../binaries/guests/GLTRI32.EXE");
const GLSL2_EXE: &[u8] = include_bytes!("../binaries/guests/GLSL2.EXE");
const GLSL232_EXE: &[u8] = include_bytes!("../binaries/guests/GLSL232.EXE");
const GL33_EXE: &[u8] = include_bytes!("../binaries/guests/GL33.EXE");
const GL3332_EXE: &[u8] = include_bytes!("../binaries/guests/GL3332.EXE");
const GLFIX_EXE: &[u8] = include_bytes!("../binaries/guests/GLFIX.EXE");
const GLFIX32_EXE: &[u8] = include_bytes!("../binaries/guests/GLFIX32.EXE");
const GLPICK_EXE: &[u8] = include_bytes!("../binaries/guests/GLPICK.EXE");
const GLPICK32_EXE: &[u8] = include_bytes!("../binaries/guests/GLPICK32.EXE");

const GLTRI_COLOURS: &[(&str, u32)] =
    &[("clear", 0x00_0080), ("yellow", 0xFF_FF00), ("white", 0xFF_FFFF), ("magenta", 0xFF_00FF), ("green", 0x00_FF00)];
const GLSL2_COLOURS: &[(&str, u32)] = &[
    ("buffer, tinted", 0xFF_8000),
    ("texel red", 0xFF_0000),
    ("texel white", 0xFF_FFFF),
    ("loop magenta", 0xFF_00FF),
    ("matrix blue", 0x00_00FF),
    ("fixed function green", 0x00_FF00),
    ("gl_FrontColor cyan", 0x00_FFFF),
    ("gl_BackColor yellow", 0xFF_FF00),
];
const GL33_COLOURS: &[(&str, u32)] = &[
    ("framebuffer red", 0xFF_0000),
    ("framebuffer green", 0x00_FF00),
    ("instances blue", 0x00_00FF),
    ("copied yellow", 0xFF_FF00),
    ("multisample cyan", 0x00_FFFF),
    ("multisample half green", 0x00_8000),
    ("clip distance orange", 0xFF_8000),
    ("stencilled half blue", 0x00_0080),
];
const GLPICK_COLOURS: &[(&str, u32)] = &[
    ("colour-mapped magenta", 0xFF_00FF),
    ("index-mapped orange", 0xFF_8000),
    ("stencil-mapped green", 0x00_FF00),
    ("clipped yellow", 0xFF_FF00),
    ("outlined cyan", 0x00_FFFF),
    ("antialiased half green", 0x00_8000),
    ("offset outline white", 0xFF_FFFF),
    ("back face red", 0xFF_0000),
    ("evaluated purple", 0x80_00FF),
    ("first-vertex orange", 0xFF_8000),
];
const GLFIX_COLOURS: &[(&str, u32)] = &[
    ("stencilled blue", 0x00_00FF),
    ("fogged red", 0xFF_8080),
    ("fog coordinate", 0x80_0080),
    ("two units", 0x80_80FF),
    ("logic op green", 0x00_FF00),
    ("copied red", 0x80_0000),
];

const WM_CLOSE: u32 = 0x0010;

fn run(name: &str, bytes: &'static [u8], title: &str, colours: &[(&str, u32)]) {
    drive::own("opengl");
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
        let mut shared = program.shared.borrow_mut();
        let window = shared.gui.windows.iter().find(|w| w.title == title).expect("its window");
        let hwnd = window.hwnd;
        // (A big frame is a layer over the surface: #214.)
        otw_vm::win32::gdi::flatten_layer(&mut shared, hwnd);
        let surface = shared.gdi.surfaces.get(&hwnd).expect("the window's surface");
        let count = |rgb: u32| surface.pixels.iter().filter(|&&p| p == rgb).count();
        // The frame is in the window.
        for &(what, rgb) in colours {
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
    run("GLTRI.EXE", GLTRI_EXE, "OpenGL test", GLTRI_COLOURS);
    run("GLTRI32.EXE", GLTRI32_EXE, "OpenGL test", GLTRI_COLOURS);
}

#[test]
fn glsl_shaders_draw_in_an_opengl_2_1_context() {
    run("GLSL2.EXE", GLSL2_EXE, "GLSL2", GLSL2_COLOURS);
    run("GLSL232.EXE", GLSL232_EXE, "GLSL2", GLSL2_COLOURS);
}

#[test]
fn a_core_profile_context_draws_through_a_framebuffer_object() {
    run("GL33.EXE", GL33_EXE, "GL33", GL33_COLOURS);
    run("GL3332.EXE", GL3332_EXE, "GL33", GL33_COLOURS);
}

#[test]
fn selection_feedback_and_pixel_maps_work_in_a_program() {
    run("GLPICK.EXE", GLPICK_EXE, "GLPICK", GLPICK_COLOURS);
    run("GLPICK32.EXE", GLPICK32_EXE, "GLPICK", GLPICK_COLOURS);
}

#[test]
fn the_fixed_functions_fragment_operations_draw() {
    run("GLFIX.EXE", GLFIX_EXE, "GLFIX", GLFIX_COLOURS);
    run("GLFIX32.EXE", GLFIX32_EXE, "GLFIX", GLFIX_COLOURS);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
