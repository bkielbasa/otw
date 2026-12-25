//! SetThreadIdealProcessor's answers (Windows', `conf2229.c`,
//! testdata/conf2229-windows-x64.txt and -x86, but the previous ideal
//! processor, which is OTW's 0) and `_hwrite` as `_lwrite`, as a 32-bit
//! and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both};

const K32: &str = "KERNEL32.dll";
const CURRENT_THREAD: u32 = -2i32 as u32;

#[test]
fn set_thread_ideal_processor_answers_minus_one_past_the_systems_processors() {
    for (ctx, mut m) in both() {
        let set = |m: &mut super::super::testing::Sparse, thread: u32, processor: u32| {
            ctx.shared.borrow_mut().last_error = 0xBEEF;
            let value = api(&ctx, m, K32, "SetThreadIdealProcessor", &[thread, processor]) as i32;
            assert_eq!(ctx.shared.borrow().last_error, 0xBEEF, "the last error left");
            value
        };
        assert_eq!(set(&mut m, CURRENT_THREAD, 0), 0);
        let maximum = if m.1 == 8 { 64 } else { 32 };
        assert_eq!(set(&mut m, CURRENT_THREAD, maximum), 0, "asked");
        assert_eq!(set(&mut m, CURRENT_THREAD, 33), 0, "33 is below the system's 64");
        assert_eq!(set(&mut m, CURRENT_THREAD, 65), -1);
        assert_eq!(set(&mut m, 0, 0), -1, "NULL thread");
    }
}

#[test]
fn hwrite_writes_as_lwrite_does() {
    let drive = crate::win32::crt::TestDir::drive("hwrite2229");
    for (ctx, mut m) in both() {
        super::super::testing::put(&mut m, 0x1000, "C:\\H.TXT", false);
        super::super::testing::put(&mut m, 0x1100, "hello", false);
        let file = api(&ctx, &mut m, K32, "_lcreat", &[0x1000, 0]);
        assert_ne!(file as i32, -1);
        assert_eq!(api(&ctx, &mut m, K32, "_hwrite", &[file, 0x1100, 5]), 5);
        assert_eq!(api(&ctx, &mut m, K32, "_hwrite", &[file, 0x1100, 0]), 0);
        api(&ctx, &mut m, K32, "_lclose", &[file]);
        assert_eq!(std::fs::read(drive.join("H.TXT")).unwrap(), b"hello");
    }
}
