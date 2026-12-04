//! RegisterWaitForSingleObject in a 64-bit process: a thread of its own
//! waits for the object and calls the program's callback each time it is
//! signalled (or the wait times out), until UnregisterWait(Ex).
//!
//! A sandbox's broker serves its targets this way: Chromium's thread pool
//! registers a wait on each IPC channel's "ping" event and answers the
//! target's call in the callback.
//!
//! The thread runs [`STUB`] on a block of its own: a stop event and the
//! object (waited on together, the stop event first: a signalled object
//! must not keep the thread from stopping), the callback, its context,
//! the timeout, the WT_* flags, WaitForMultipleObjects' thunk, and the
//! completion event UnregisterWaitEx hands it with SetEvent's thunk: the
//! thread sets that event on its way out, once no callback is under way
//! any more (#128).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory};

/// WT_EXECUTEONLYONCE.
pub const EXECUTE_ONLY_ONCE: u32 = 8;

/// The wait thread's code (x64), its block in RCX:
/// ```text
///     push rbx; sub rsp, 0x20; mov rbx, rcx
/// again:
///     r = WaitForMultipleObjects(2, &block.handles, FALSE, block.timeout)
///     if r == WAIT_TIMEOUT: fired = TRUE
///     else if r != 1: goto done       (the stop event, or an error)
///     else fired = FALSE
///     block.callback(block.context, fired)
///     if !(block.flags & WT_EXECUTEONLYONCE): goto again
/// done:
///     event = xchg(block.completion, EXITED)
///     if event: block.set_event(event)
///     add rsp, 0x20; pop rbx; return 0
/// ```
pub const STUB: [u8; 82] = [
    0x53, // push rbx
    0x48, 0x83, 0xEC, 0x20, // sub rsp, 0x20
    0x48, 0x89, 0xCB, // mov rbx, rcx
    0xB9, 0x02, 0x00, 0x00, 0x00, // again: mov ecx, 2
    0x48, 0x89, 0xDA, // mov rdx, rbx
    0x45, 0x31, 0xC0, // xor r8d, r8d
    0x44, 0x8B, 0x4B, 0x20, // mov r9d, [rbx + 0x20]
    0xFF, 0x53, 0x28, // call [rbx + 0x28]
    0x3D, 0x02, 0x01, 0x00, 0x00, // cmp eax, 0x102
    0x74, 0x08, // je timed_out
    0xFF, 0xC8, // dec eax (the object: 1)
    0x75, 0x16, // jne done
    0x31, 0xD2, // xor edx, edx
    0xEB, 0x05, // jmp call
    0xBA, 0x01, 0x00, 0x00, 0x00, // timed_out: mov edx, 1
    0x48, 0x8B, 0x4B, 0x18, // call: mov rcx, [rbx + 0x18]
    0xFF, 0x53, 0x10, // call [rbx + 0x10]
    0xF6, 0x43, 0x24, 0x08, // test byte [rbx + 0x24], WT_EXECUTEONLYONCE
    0x74, 0xCD, // jz again
    0xB9, EXITED as u8, 0x00, 0x00, 0x00, // done: mov ecx, EXITED
    0x87, 0x4B, 0x38, // xchg [rbx + 0x38], ecx
    0x85, 0xC9, // test ecx, ecx
    0x74, 0x03, // jz out
    0xFF, 0x53, 0x40, // call [rbx + 0x40]
    0x48, 0x83, 0xC4, 0x20, // out: add rsp, 0x20
    0x5B, // pop rbx
    0x31, 0xC0, // xor eax, eax
    0xC3, // ret
];

/// The block's layout. The handles waited on: the stop event first.
const STOP: u32 = 0x00;
/// The object (the second).
const OBJECT: u32 = 0x08;
const CALLBACK: u32 = 0x10;
const CONTEXT: u32 = 0x18;
const TIMEOUT: u32 = 0x20;
const FLAGS: u32 = 0x24;
const WAIT: u32 = 0x28;
/// The thread's handle (for UnregisterWaitEx to wait for it).
const THREAD: u32 = 0x30;
/// UnregisterWaitEx's completion event (32 bits), for the thread to set on
/// its way out; [`EXITED`] once the thread is on its way out.
const COMPLETION: u32 = 0x38;
/// SetEvent's thunk.
const SET_EVENT: u32 = 0x40;
const BLOCK_SIZE: u32 = 0x48;

/// What the thread leaves in `COMPLETION` on its way out (not a handle).
const EXITED: u32 = 1;

fn call<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// The stub's address in this process (written on first use).
fn stub<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M) -> Option<u32> {
    if let Some(at) = ctx.shared.borrow().wait_stub {
        return Some(at);
    }
    // MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READ: the code is OTW's.
    let at = call(ctx, memory, "VirtualAlloc", &[0, 0x1000, 0x3000, 0x20]);
    if at == 0 {
        return None;
    }
    memory.write_bytes(at, &STUB)?;
    ctx.shared.borrow_mut().wait_stub = Some(at);
    Some(at)
}

/// RegisterWaitForSingleObject(&wait, object, callback, context,
/// timeout, flags): the wait's handle (its block), or `None`.
pub fn register<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, object: u32, callback: u32, context: u64, timeout: u32, flags: u32) -> Option<u32> {
    let code = stub(ctx, memory)?;
    let wait = crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", "WaitForMultipleObjects")?;
    let set_event = crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", "SetEvent")?;
    let block = ctx.shared.borrow_mut().heap.alloc(BLOCK_SIZE)?;
    let stop = call(ctx, memory, "CreateEventW", &[0, 1, 0, 0]);
    let mut bytes = vec![0u8; BLOCK_SIZE as usize];
    let mut put = |at: u32, value: u64| bytes[at as usize..at as usize + 8].copy_from_slice(&value.to_le_bytes());
    put(STOP, u64::from(stop));
    put(OBJECT, u64::from(object));
    put(CALLBACK, u64::from(callback));
    put(CONTEXT, context);
    put(WAIT, u64::from(wait));
    put(SET_EVENT, u64::from(set_event));
    bytes[TIMEOUT as usize..TIMEOUT as usize + 4].copy_from_slice(&timeout.to_le_bytes());
    bytes[FLAGS as usize..FLAGS as usize + 4].copy_from_slice(&flags.to_le_bytes());
    memory.write_bytes(block, &bytes)?;
    let thread = call(ctx, memory, "CreateThread", &[0, 0x1_0000, code, block, 0, 0]);
    if thread == 0 {
        return None;
    }
    let _ = memory.write_u64(block + THREAD, u64::from(thread));
    ctx.shared.borrow_mut().waits.insert(block);
    Some(block)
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
    fn the_stub_jumps_land_on_instructions() {
        let target = |at: usize| (at as isize + 2 + STUB[at + 1] as i8 as isize) as usize;
        // je timed_out, jne done, jmp call, jz again, jz out.
        assert_eq!(target(31), 41);
        assert_eq!(target(35), 59);
        assert_eq!(target(39), 46);
        assert_eq!(target(57), 8);
        assert_eq!(target(69), 74);
        assert_eq!(STUB[8], 0xB9, "again: mov ecx, 2");
        assert_eq!(STUB[41], 0xBA, "timed_out: mov edx, 1");
        assert_eq!(&STUB[46..48], &[0x48, 0x8B], "call: mov rcx, [rbx + 0x18]");
        assert_eq!(&STUB[59..64], &[0xB9, EXITED as u8, 0, 0, 0], "done: mov ecx, EXITED");
        assert_eq!(&STUB[64..66], &[0x87, 0x4B], "xchg [rbx + d8], ecx");
        assert_eq!(&STUB[71..73], &[0xFF, 0x53], "call [rbx + d8]");
        assert_eq!(&STUB[74..78], &[0x48, 0x83, 0xC4, 0x20], "out: add rsp, 0x20");
        // WaitForMultipleObjects' 1 (the object) calls back; 0 (the stop
        // event, which comes first) ends the thread.
        assert_eq!(&STUB[33..37], &[0xFF, 0xC8, 0x75, 0x16], "dec eax; jne done");
        assert_eq!((STOP, OBJECT), (0, 8));
        assert_eq!(STUB[66], COMPLETION as u8);
        assert_eq!(STUB[73], SET_EVENT as u8);
        assert!(BLOCK_SIZE >= SET_EVENT + 8);
        // The block's fields the code reads.
        assert_eq!(STUB[22], TIMEOUT as u8);
        assert_eq!(STUB[25], WAIT as u8);
        assert_eq!(STUB[49], CONTEXT as u8);
        assert_eq!(STUB[52], CALLBACK as u8);
        assert_eq!(STUB[55], FLAGS as u8);
        assert_eq!(STUB[56], EXECUTE_ONLY_ONCE as u8);
    }
}
