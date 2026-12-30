//! #2969: what a child takes of its parent that decides whether the user
//! may be asked anything when it cannot start.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::parent;
use crate::win32::{nt6::testing::Sparse, ApiContext, LaunchOptions};

fn idle(_: &ApiContext, _: &mut Sparse) -> u32 {
    0
}

/// (A service's or not, the error mode it starts with).
fn child(ctx: &ApiContext, options: LaunchOptions) -> (bool, u32) {
    let shared = super::prepare(ctx, b"C:\\CHILD.EXE", b"C:\\CHILD.EXE", b"C:\\", options, false).state();
    let state = shared.borrow();
    (state.start.unattended, state.error_mode)
}

#[test]
fn a_services_children_are_unattended_and_no_error_boxes_is_inherited() {
    let (ctx, _memory) = parent(idle);
    let plain = LaunchOptions::default;
    assert_eq!(child(&ctx, plain()), (false, 0));
    assert_eq!(child(&ctx, LaunchOptions { service: true, ..plain() }), (true, 0));
    // SEM_FAILCRITICALERRORS goes on to the child; SEM_NOGPFAULTERRORBOX
    // is left as it was.
    ctx.shared.borrow_mut().error_mode = 3;
    assert_eq!(child(&ctx, plain()), (false, 1));
    // CREATE_DEFAULT_ERROR_MODE.
    assert_eq!(child(&ctx, LaunchOptions { creation_flags: 0x0400_0000, ..plain() }), (false, 0));
    ctx.shared.borrow_mut().start.unattended = true;
    assert_eq!(child(&ctx, plain()), (true, 1));
}
