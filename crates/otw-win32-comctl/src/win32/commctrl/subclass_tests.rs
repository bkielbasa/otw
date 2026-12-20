//! Tests of window subclassing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

#[test]
fn def_subclass_proc_of_a_window_not_subclassed_is_def_window_procs() {
    // DefSubclassProc after RemoveWindowSubclass (the usual end of a
    // subclass's WM_NCDESTROY): DefWindowProc's WM_SETTEXT borrows the
    // process's state mutably, and the lookup's borrow was still alive.
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    memory.write_bytes(0x1000, b"title\0");
    let set = dispatch(&ctx, &mut memory, "DefSubclassProc", &[0x1234, 0x000C, 0, 0x1000]).unwrap().value;
    assert_eq!(set, 1);
    assert!(ctx.shared.try_borrow_mut().is_ok());
}
