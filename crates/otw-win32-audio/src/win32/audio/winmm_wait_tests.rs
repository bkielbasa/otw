//! A device's callback thread with nothing to call waits off the CPU for
//! a callback or its device's end (#2254): the scheduler's looks while
//! neither comes do not run it. With no wait filed it was ready at every
//! look, and ran, found nothing and came off again each time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const THREAD: u32 = 7;
const TOKEN: u32 = 3;

fn ready(ctx: &ApiContext) -> Option<bool> {
    callback_ready(&ctx.shared.borrow(), THREAD)
}

#[test]
fn a_callback_thread_off_the_cpu_runs_only_for_a_callback_or_its_devices_end() {
    let ctx = ApiContext::default();
    assert_eq!(ready(&ctx), None, "not a callback thread that waits");
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.insert(TOKEN, Callbacks { function: 0x4000, queue: VecDeque::new(), open: true });
    ctx.shared.borrow_mut().ext.get_mut::<CallbackWaits>().0.insert(THREAD, TOKEN);
    // Nothing queued: a thousand looks, run by none.
    assert_eq!((0..1000).filter(|_| ready(&ctx) != Some(false)).count(), 0);
    assert_eq!(callback_ready(&ctx.shared.borrow(), THREAD + 1), None, "another thread");
    // A callback queued: it runs.
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.get_mut(&TOKEN).unwrap().queue.push_back((0x4000, vec![1, 0x3BD, 0, 0, 0]));
    assert_eq!(ready(&ctx), Some(true));
    // On the CPU again it waits no more.
    on_cpu(&ctx, THREAD);
    assert_eq!(ready(&ctx), None);
    // Its device closed (the thread ends), or gone: it runs.
    ctx.shared.borrow_mut().ext.get_mut::<CallbackWaits>().0.insert(THREAD, TOKEN);
    {
        let mut shared = ctx.shared.borrow_mut();
        let callbacks = shared.ext.get_mut::<crate::win32::audio::State>().callbacks.get_mut(&TOKEN).unwrap();
        callbacks.queue.clear();
        callbacks.open = false;
    }
    assert_eq!(ready(&ctx), Some(true));
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().callbacks.remove(&TOKEN);
    assert_eq!(ready(&ctx), Some(true));
}
