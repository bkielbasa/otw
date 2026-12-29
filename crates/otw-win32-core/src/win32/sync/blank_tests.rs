//! A wait for the vertical blank made again after the thread came off the
//! CPU is for the same blank (#2288).

use super::testing::goes_on_with_its_blank;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};

#[test]
fn the_wait_made_again_is_for_the_same_blank() {
    let ctx = ApiContext::default();
    let mut answers = Vec::new();
    goes_on_with_its_blank(&ctx, 8, &mut |memory| answers.push(wait_for_blank(&ctx, memory)));
    assert_eq!(answers, [false, false, true], "twice off the CPU, then the blank");
}

#[test]
fn dwm_flush_made_again_waits_for_the_same_blank() {
    for ptr_size in [8, 4] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        goes_on_with_its_blank(&ctx, ptr_size, &mut |memory| {
            let args = Args::new(Vec::new(), ptr_size == 8);
            let answer = SystemCalls::call(&ctx, memory, "dwmapi.dll", &ImportName::ByName("DwmFlush".into()), &args, 0).expect("DwmFlush");
            assert_eq!(answer.value, 0, "S_OK");
        });
    }
}

#[test]
fn waiting_for_the_vertical_blank_always_waits() {
    // A caller looping on the wait (Firefox's vertical-blank thread) is
    // held at most a frame and at least a millisecond each time.
    assert_eq!([0, 1, 15, 16].map(vblank_wait), [16, 15, 1, 16]);
    assert!((0..1000).all(|t| (1..=16).contains(&vblank_wait(t))));
    // Successive waits land on the blanks.
    let mut t = 3;
    for _ in 0..5 {
        t += u64::from(vblank_wait(t));
        assert_eq!(t % 16, 0);
    }
}
