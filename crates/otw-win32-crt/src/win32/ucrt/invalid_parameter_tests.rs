//! `_set_invalid_parameter_handler` (#2003): GLib (GIMP 3) pushes an
//! empty handler around CRT calls and, popping it, checks that the handler
//! it gets back is the one it pushed; OTW gave back 0 and GLib stopped
//! with "g_win32_pop_invalid_parameter_handler: assertion
//! 'handler->pushed_handler == popped_handler' failed".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::tests::Sparse;

fn value(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn set_invalid_parameter_handler_gives_back_the_one_before() {
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let (glib, empty) = (0x7FF8_1234_5000u64, 0x7FF8_1234_6000u64);
    assert_eq!(value(&ctx, &mut m, "_get_invalid_parameter_handler", &[]), 0, "none at first");
    assert_eq!(value(&ctx, &mut m, "_set_invalid_parameter_handler", &[glib]), 0);
    // GLib's push, then its pop.
    assert_eq!(value(&ctx, &mut m, "_set_invalid_parameter_handler", &[empty]), glib);
    assert_eq!(value(&ctx, &mut m, "_get_invalid_parameter_handler", &[]), empty);
    assert_eq!(value(&ctx, &mut m, "_set_invalid_parameter_handler", &[glib]), empty, "the one pushed, whole");
    assert_eq!(value(&ctx, &mut m, "_get_invalid_parameter_handler", &[]), glib);
    // The thread's own handler is another.
    assert_eq!(value(&ctx, &mut m, "_get_thread_local_invalid_parameter_handler", &[]), 0);
    assert_eq!(value(&ctx, &mut m, "_set_invalid_parameter_handler", &[0]), glib);
}
