//! GDI32's masked and transformed transfers and region shapes on device
//! contexts: GDIBLT.EXE and GDIBLT32.EXE (built from
//! scripts/guests/gdiblt.c by scripts/build-gdi-guests.sh) draw with
//! MaskBlt (foreground and background ROPs by a monochrome mask),
//! PlgBlt (onto parallelograms, with a mask), TransparentBlt (MSIMG32)
//! and GdiTransparentBlt (stretched, without a colour key), FrameRgn,
//! CreateRoundRectRgn and CreateEllipticRgn on memory DCs and a window's,
//! check the pixels with GetPixel and end with 0 when every check passed,
//! else 100 times the first failed check plus the number failed (#200).

use std::{cell::RefCell, rc::Rc};

use otw_vm::{kernel::pe::PeImage, session::Session, vm::Vm, win32::SharedState};

const GDIBLT_EXE: &[u8] = include_bytes!("../binaries/guests/GDIBLT.EXE");
const GDIBLT32_EXE: &[u8] = include_bytes!("../binaries/guests/GDIBLT32.EXE");

fn run(name: &'static str, exe: &'static [u8]) {
    let session = Session::new();
    let load = move |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(exe.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![(name.to_string(), image)], shared, name.to_string()).map_err(|e| e.to_string())
    };
    session.spawn(name, (1024, 768), load).unwrap();
    let mut exits = Vec::new();
    for _ in 0..16 {
        session.run_programs();
        exits.extend(session.take_exits());
        if !exits.is_empty() {
            break;
        }
    }
    assert_eq!(exits.len(), 1, "{name} ended");
    assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0), "{name}: 100 * first failed check + failed checks");
}

#[test]
#[ignore = "runs a guest program through the whole GDI path: slow; `make test-real`"]
fn masked_and_turned_blits_and_round_regions_draw_as_documented_64_bit() {
    run("GDIBLT.EXE", GDIBLT_EXE);
}

#[test]
#[ignore = "runs a guest program through the whole GDI path: slow; `make test-real`"]
fn masked_and_turned_blits_and_round_regions_draw_as_documented_32_bit() {
    run("GDIBLT32.EXE", GDIBLT32_EXE);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
