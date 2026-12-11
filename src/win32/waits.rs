//! RegisterWaitForSingleObject: a thread of its own waits for the object
//! and calls the program's callback each time it is signalled (or the wait
//! times out), until UnregisterWait(Ex).
//!
//! A sandbox's broker serves its targets this way: Chromium's thread pool
//! registers a wait on each IPC channel's "ping" event and answers the
//! target's call in the callback.
//!
//! The thread is a built-in entry (`OTW_WaitThread`, `workers`), as a
//! timer-queue timer's is: it waits in OTW for a stop event and the object
//! (the stop event first: a signalled object must not keep the thread from
//! stopping), with the timeout, and goes on in the callback as the thread's
//! own code, which returns into the entry (#313). (It ran x64 code OTW wrote
//! into a 64-bit process, and i386 code into a 32-bit one: an ARM64
//! program's thread would have run x64 bytes.) On its way out it sets the
//! completion event UnregisterWaitEx handed it, once no callback is under
//! way any more (#128).
//!
//! The block a wait (or a timer) is known by begins with the fields below;
//! `workers` adds its own past [`BLOCK_SIZE`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory};

/// The block's layout: the stop event (8 bytes), ...
pub(crate) const STOP: u32 = 0x00;
/// ... the callback and its context (whole), ...
pub(crate) const CALLBACK: u32 = 0x10;
pub(crate) const CONTEXT: u32 = 0x18;
/// ... a registered wait's timeout (ms) and WT_* flags, ...
pub(crate) const TIMEOUT: u32 = 0x20;
pub(crate) const FLAGS: u32 = 0x24;
/// ... the thread's handle (for UnregisterWaitEx to wait for it), ...
pub(crate) const THREAD: u32 = 0x30;
/// ... and UnregisterWaitEx's completion event (32 bits), for the thread
/// to set on its way out; [`EXITED`] once the thread is on its way out.
pub(crate) const COMPLETION: u32 = 0x38;
pub(crate) const BLOCK_SIZE: u32 = 0x48;

/// What the thread leaves in `COMPLETION` on its way out (not a handle).
pub(crate) const EXITED: u32 = 1;

fn call<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// RegisterWaitForSingleObject(&wait, object, callback, context,
/// timeout, flags): the wait's handle (its block), or `None`.
pub fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, callback: u64, context: u64, timeout: u32, flags: u32) -> Option<u32> {
    crate::win32::workers::register_wait(ctx, memory, object, callback, context, timeout, flags)
}

/// UnregisterWait(Ex)(wait, completion): the thread stops waiting; with
/// INVALID_HANDLE_VALUE as completion, the call returns once a callback
/// under way has returned (however long that takes, as on Windows); with
/// an event, the event is set then: the thread sets it on its way out
/// (set at once, it let a program free a callback's context under the
/// callback, #128).
///
/// The caller may come off the CPU while it waits for the wait's thread
/// (a worker thread's wait does at once); the call is then made again
/// when it runs next, and that call goes on waiting (#124). Answered at
/// once (the wait no longer registered), it let Firefox's sandbox broker
/// free a channel's context while the channel's callback could still run
/// on it.
pub fn unregister<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, wait: u32, completion: u32) -> bool {
    let first = ctx.shared.borrow_mut().waits.remove(&wait);
    let again = !first && ctx.shared.borrow().waits_stopping.contains(&wait);
    if !first && !again {
        return false;
    }
    let thread = memory.read_u64(wait + THREAD).unwrap_or(0) as u32;
    if first {
        // The completion event goes to the thread before it is told to
        // stop; a thread already on its way out (a WT_EXECUTEONLYONCE
        // wait whose callback returned) has left EXITED there instead,
        // and the event is set here.
        let event = completion != u32::MAX && completion != 0;
        let handed = event && matches!(memory.compare_exchange_u32(wait + COMPLETION, 0, completion), Some(Ok(_)));
        let stop = memory.read_u64(wait + STOP).unwrap_or(0) as u32;
        call(ctx, memory, "SetEvent", &[stop]);
        if event && !handed {
            call(ctx, memory, "SetEvent", &[completion]);
        }
    }
    // A blocking unregister made in the wait's own callback would wait for
    // itself: the thread stops once the callback returns.
    let own = matches!(
        ctx.shared.borrow().sync.objects.get(&thread),
        Some(crate::win32::sync::Object::Thread { id, .. }) if *id == memory.current_thread()
    );
    if (completion == u32::MAX || again) && !own {
        ctx.shared.borrow_mut().waits_stopping.insert(wait);
        let result = call(ctx, memory, "WaitForSingleObject", &[thread, u32::MAX]);
        // WAIT_OBJECT_0 with the thread still running: the caller came off
        // the CPU, and makes the call again.
        let off_cpu = result == 0 && !crate::win32::sync::thread_handle_ended(ctx, thread);
        if !off_cpu {
            ctx.shared.borrow_mut().waits_stopping.remove(&wait);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::sync::Object;

    /// A worker thread (2) of a 64-bit process: it comes off the CPU when
    /// it waits.
    struct Worker(Vec<u8>);
    impl GuestMemory for Worker {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn current_thread(&self) -> u32 {
            2
        }
        fn suspend_thread(&mut self) -> bool {
            true
        }
    }

    #[test]
    fn unregister_wait_ex_made_again_still_waits_for_the_callback() {
        // Firefox's parent (its sandbox broker's channels) calls
        // UnregisterWaitEx(wait, INVALID_HANDLE_VALUE) from a worker
        // thread, then frees what the callback uses. The worker comes off
        // the CPU waiting for the wait's thread; the call it makes again
        // must go on waiting, not return at once (#124).
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x200]);
        let (wait, stop, thread) = (0x100, 0x5000_0004, 0x5000_0008);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.objects.insert(stop, Object::Event { manual: true, signaled: false });
            shared.sync.objects.insert(thread, Object::Thread { id: 7, exit: None });
            shared.waits.insert(wait);
        }
        memory.write_u64(wait + STOP, u64::from(stop)).unwrap();
        memory.write_u64(wait + THREAD, u64::from(thread)).unwrap();

        assert!(unregister(&ctx, &mut memory, wait, u32::MAX));
        assert!(matches!(ctx.shared.borrow().sync.objects.get(&stop), Some(Object::Event { signaled: true, .. })), "the wait's thread is told to stop");
        assert!(ctx.shared.borrow().sync.waits_for_thread(2), "the caller came off the CPU waiting for the thread");
        ctx.shared.borrow_mut().sync.objects.insert(stop, Object::Event { manual: true, signaled: false });

        // Made again while the wait's thread still runs (its callback under
        // way): it waits again, and does not stop the thread a second time.
        assert!(unregister(&ctx, &mut memory, wait, u32::MAX));
        assert!(ctx.shared.borrow().sync.waits_for_thread(2), "still waiting for the callback");
        assert!(matches!(ctx.shared.borrow().sync.objects.get(&stop), Some(Object::Event { signaled: false, .. })));

        // The thread ended: the call made again returns, and the wait is gone.
        ctx.shared.borrow_mut().sync.objects.insert(thread, Object::Thread { id: 7, exit: Some(0) });
        assert!(unregister(&ctx, &mut memory, wait, u32::MAX));
        assert!(!ctx.shared.borrow().waits_stopping.contains(&wait));
        assert!(!unregister(&ctx, &mut memory, wait, u32::MAX), "no longer a wait");
    }

    /// A wait's block, its stop event and thread (7, running), registered.
    fn registered(ctx: &ApiContext, memory: &mut Worker) -> (u32, u32, u32) {
        let (wait, stop, thread) = (0x100, 0x5000_0004, 0x5000_0008);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.objects.insert(stop, Object::Event { manual: true, signaled: false });
            shared.sync.objects.insert(thread, Object::Thread { id: 7, exit: None });
            shared.waits.insert(wait);
        }
        memory.write_u64(wait + STOP, u64::from(stop)).unwrap();
        memory.write_u64(wait + THREAD, u64::from(thread)).unwrap();
        (wait, stop, thread)
    }

    fn signaled(ctx: &ApiContext, event: u32) -> bool {
        matches!(ctx.shared.borrow().sync.objects.get(&event), Some(Object::Event { signaled: true, .. }))
    }

    #[test]
    fn unregister_wait_ex_with_an_event_leaves_it_to_the_thread() {
        // UnregisterWaitEx(wait, event): the event is set once a callback
        // under way has returned, so the thread sets it on its way out;
        // set at once, a program freeing the callback's context when it is
        // set frees it under the callback (#128).
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x200]);
        let (wait, stop, _) = registered(&ctx, &mut memory);
        let done = 0x5000_000C;
        ctx.shared.borrow_mut().sync.objects.insert(done, Object::Event { manual: true, signaled: false });
        assert!(unregister(&ctx, &mut memory, wait, done));
        assert!(signaled(&ctx, stop), "the wait's thread is told to stop");
        assert!(!signaled(&ctx, done), "not before the thread is out of the callback");
        assert_eq!(memory.read_u32(wait + COMPLETION), Some(done), "the thread's to set");
        assert!(!ctx.shared.borrow().sync.waits_for_thread(2), "the caller does not wait");
        assert!(!ctx.shared.borrow().waits_stopping.contains(&wait));
        assert!(!unregister(&ctx, &mut memory, wait, done));
    }

    #[test]
    fn unregister_wait_ex_after_the_thread_left_sets_the_event_itself() {
        // A WT_EXECUTEONLYONCE wait whose callback returned: its thread is
        // on its way out (it left EXITED), and will not set the event.
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x200]);
        let (wait, _, _) = registered(&ctx, &mut memory);
        let done = 0x5000_000C;
        ctx.shared.borrow_mut().sync.objects.insert(done, Object::Event { manual: true, signaled: false });
        memory.write_u32(wait + COMPLETION, EXITED).unwrap();
        assert!(unregister(&ctx, &mut memory, wait, done));
        assert!(signaled(&ctx, done));
    }

    #[test]
    fn a_blocking_unregister_waits_as_long_as_the_callback_runs() {
        // Windows waits until the callback has returned, however long; a
        // five-second limit let the caller go on under a long callback.
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x200]);
        let (wait, _, _) = registered(&ctx, &mut memory);
        assert!(unregister(&ctx, &mut memory, wait, u32::MAX));
        assert_eq!(ctx.shared.borrow().sync.wait_timeout_of(2), Some(u32::MAX));
    }

    #[test]
    fn a_blocking_unregister_in_the_callback_does_not_wait_for_itself() {
        let ctx = ApiContext::default();
        let mut memory = Worker(vec![0; 0x200]);
        let (wait, stop, thread) = registered(&ctx, &mut memory);
        // The wait's thread is the caller (2).
        ctx.shared.borrow_mut().sync.objects.insert(thread, Object::Thread { id: 2, exit: None });
        assert!(unregister(&ctx, &mut memory, wait, u32::MAX));
        assert!(signaled(&ctx, stop));
        assert!(!ctx.shared.borrow().sync.waits_for_thread(2));
        assert!(!ctx.shared.borrow().waits_stopping.contains(&wait));
    }

    #[test]
    fn a_32_bit_wait_hands_its_completion_event_to_its_thread() {
        // Firefox's launcher: UnregisterWaitEx(wait, event) on its wait on
        // the browser process (#207). Its wait has a thread now (#237),
        // which sets the event on its way out, as a 64-bit one's does.
        struct Worker32(Worker);
        impl GuestMemory for Worker32 {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                4
            }
            fn current_thread(&self) -> u32 {
                2
            }
            fn suspend_thread(&mut self) -> bool {
                true
            }
        }
        let ctx = ApiContext::default();
        let mut memory = Worker32(Worker(vec![0; 0x200]));
        let (wait, stop, thread) = (0x100, 0x5000_0004, 0x5000_0008);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.sync.objects.insert(stop, Object::Event { manual: true, signaled: false });
            shared.sync.objects.insert(thread, Object::Thread { id: 7, exit: None });
            shared.waits.insert(wait);
        }
        memory.write_u32(wait + STOP, stop).unwrap();
        memory.write_u32(wait + THREAD, thread).unwrap();
        let done = 0x5000_000C;
        ctx.shared.borrow_mut().sync.objects.insert(done, Object::Event { manual: true, signaled: false });
        assert!(unregister(&ctx, &mut memory, wait, done));
        assert!(signaled(&ctx, stop), "the wait's thread is told to stop");
        assert!(!signaled(&ctx, done), "the thread sets it on its way out");
        assert_eq!(memory.read_u32(wait + COMPLETION), Some(done));
        assert!(!unregister(&ctx, &mut memory, wait, done), "no longer a wait");
    }
}
