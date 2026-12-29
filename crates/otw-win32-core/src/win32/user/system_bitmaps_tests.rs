//! OBM_CHECKBOXES and DrawFrameControl's check boxes against what Windows
//! gave (`scripts/windows-oracle/obm2717.c`, run 52466861464, Windows
//! Server 2022 and 2025, x64 and x86 alike, #2717).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::xp_user::frame_control_colours;

/// The probe: "obm 32759 there=1 52x39 planes=1 bits=32 image=1".
const OBM_CHECKBOXES: u64 = 32759;

/// The box DrawFrameControl(DFC_BUTTON, `state`) draws, 13 x 13.
fn drawn(state: u32) -> Vec<Rgb> {
    let mut pixels = vec![0xFF_00FF; 169];
    for (r, colour) in frame_control_colours(Rect::new(0, 0, 13, 13), 4, state) {
        for y in r.top..r.bottom {
            for x in r.left..r.right {
                pixels[(y * 13 + x) as usize] = colour;
            }
        }
    }
    pixels
}

fn differ(a: &[Rgb], b: &[Rgb]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

#[test]
fn the_systems_check_boxes_are_there_for_a_list_to_measure() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let mut call = |name: &str, args: &[u64]| {
            let outcome = SystemCalls::call(&ctx, &mut memory, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap();
            outcome.value as u32
        };
        for (name, args) in [("LoadBitmapA", &[0, OBM_CHECKBOXES][..]), ("LoadBitmapW", &[0, OBM_CHECKBOXES]), ("LoadImageW", &[0, OBM_CHECKBOXES, 0, 0, 0, 0])] {
            let (first, second) = (call(name, args), call(name, args));
            assert_ne!(first, 0, "{name} x64 {x64}");
            assert_ne!(first, second, "one of its own each time");
            let shared = ctx.shared.borrow();
            let Some(gdi::GdiObject::Bitmap(bitmap)) = shared.gdi.objects.get(&first) else { panic!("{name}: no bitmap") };
            let picture = &bitmap.surface;
            assert_eq!((picture.width, picture.height, picture.bits_per_pixel), (52, 39, 32));
            // The cells measured to be what DrawFrameControl draws.
            for (column, state) in [0, 0x400, 0x200, 0x600].into_iter().enumerate() {
                let cell: Vec<Rgb> = (0..169).map(|at| picture.get(column as i32 * 13 + at % 13, at / 13).unwrap()).collect();
                assert_eq!(cell, drawn(state), "cell 0,{column}");
            }
        }
        assert_eq!(call("LoadBitmapW", &[0, 32767]), 0, "a number that is no bitmap's");
    }
}

/// How many of a box's pixels the states differ in: "cell 0,0
/// check+checked differ=21", "check+pushed differ=81", "cell 0,2
/// check+inactive differ=0" and so on.
#[test]
fn draw_frame_control_draws_a_check_box_and_its_tick() {
    let (empty, checked, pushed, inactive) = (drawn(0), drawn(0x400), drawn(0x200), drawn(0x100));
    assert_eq!(differ(&empty, &checked), 21);
    assert_eq!(differ(&empty, &pushed), 81);
    assert_eq!(differ(&empty, &drawn(0x600)), 81);
    assert_eq!(differ(&empty, &drawn(0x500)), 81);
    assert_eq!(differ(&pushed, &inactive), 0);
    assert_eq!(differ(&pushed, &drawn(0x600)), 21);
    assert_eq!(differ(&drawn(0x600), &drawn(0x500)), 21, "an inactive tick is grey");
    assert_eq!(differ(&empty, &drawn(8)), 0, "a three-state box that is not checked");
    // A push button stays one.
    assert_eq!(drawn(0x10)[6 * 13 + 6], sys_color(15));
}
