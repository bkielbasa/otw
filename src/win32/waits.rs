//! RegisterWaitForSingleObject: a thread of its own waits for the object
//! and calls the program's callback each time it is signalled (or the wait
//! times out), until UnregisterWait(Ex). A 64-bit process's thread runs
//! [`STUB`], a 32-bit one's [`STUB32`] (stdcall throughout, #237).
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

/// The wait thread's code (i386), its block the thread's argument: the
/// same steps as [`STUB`], every call's arguments on the stack and removed
/// by the callee (WaitForMultipleObjects, SetEvent and the program's
/// WAITORTIMERCALLBACK are stdcall in 32-bit Windows). The handles waited
/// on are 4 bytes apart: the stop event at 0, the object at [`OBJECT32`].
/// ```text
///     push ebx; mov ebx, [esp + 8]
/// again:
///     r = WaitForMultipleObjects(2, block, FALSE, block.timeout)
///     (as STUB)
///     block.callback(block.context, fired)
///     if !(block.flags & WT_EXECUTEONLYONCE): goto again
/// done:
///     event = xchg(block.completion, EXITED)
///     if event: block.set_event(event)
///     pop ebx; return 0 (ret 4)
/// ```
pub const STUB32: [u8; 70] = [
    0x53, // push ebx
    0x8B, 0x5C, 0x24, 0x08, // mov ebx, [esp + 8]
    0xFF, 0x73, 0x20, // again: push dword [ebx + 0x20] (the timeout)
    0x6A, 0x00, // push 0 (any of them)
    0x53, // push ebx (the handles)
    0x6A, 0x02, // push 2
    0xFF, 0x53, 0x28, // call [ebx + 0x28]
    0x3D, 0x02, 0x01, 0x00, 0x00, // cmp eax, 0x102
    0x74, 0x07, // je timed_out
    0x48, // dec eax (the object: 1)
    0x75, 0x16, // jne done
    0x31, 0xD2, // xor edx, edx
    0xEB, 0x05, // jmp call
    0xBA, 0x01, 0x00, 0x00, 0x00, // timed_out: mov edx, 1
    0x52, // call: push edx (fired)
    0xFF, 0x73, 0x18, // push dword [ebx + 0x18] (the context)
    0xFF, 0x53, 0x10, // call [ebx + 0x10]
    0xF6, 0x43, 0x24, 0x08, // test byte [ebx + 0x24], WT_EXECUTEONLYONCE
    0x74, 0xD5, // jz again
    0xB9, EXITED as u8, 0x00, 0x00, 0x00, // done: mov ecx, EXITED
    0x87, 0x4B, 0x38, // xchg [ebx + 0x38], ecx
    0x85, 0xC9, // test ecx, ecx
    0x74, 0x04, // jz out
    0x51, // push ecx
    0xFF, 0x53, 0x40, // call [ebx + 0x40]
    0x5B, // out: pop ebx
    0x31, 0xC0, // xor eax, eax
    0xC2, 0x04, 0x00, // ret 4
];

/// The block's layout. The handles waited on: the stop event first.
pub(crate) const STOP: u32 = 0x00;
/// The object (the second).
pub(crate) const OBJECT: u32 = 0x08;
/// The object in a 32-bit process's block, right after the stop event
/// (whose upper half is free there): an array of 4-byte handles.
const OBJECT32: u32 = 0x04;
pub(crate) const CALLBACK: u32 = 0x10;
pub(crate) const CONTEXT: u32 = 0x18;
const TIMEOUT: u32 = 0x20;
const FLAGS: u32 = 0x24;
const WAIT: u32 = 0x28;
/// The thread's handle (for UnregisterWaitEx to wait for it).
pub(crate) const THREAD: u32 = 0x30;
/// UnregisterWaitEx's completion event (32 bits), for the thread to set on
/// its way out; [`EXITED`] once the thread is on its way out.
pub(crate) const COMPLETION: u32 = 0x38;
/// SetEvent's thunk.
const SET_EVENT: u32 = 0x40;
pub(crate) const BLOCK_SIZE: u32 = 0x48;

/// What the thread leaves in `COMPLETION` on its way out (not a handle).
pub(crate) const EXITED: u32 = 1;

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
    let code: &[u8] = if memory.ptr_size() == 8 { &STUB } else { &STUB32 };
    memory.write_bytes(at, code)?;
    ctx.shared.borrow_mut().wait_stub = Some(at);
    Some(at)
}

/// A wait's block for a process with `ptr_size`-byte pointers: the stop
/// event, the object, the callback, WaitForMultipleObjects' and SetEvent's
/// thunks, then the context, the timeout and the flags. Each field in an
/// 8-byte slot; in a 32-bit process the object is also right after the
/// stop event, where the stub's WaitForMultipleObjects reads it.
fn block_bytes(ptr_size: u32, [stop, object, callback, wait, set_event]: [u64; 5], context: u64, timeout: u32, flags: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; BLOCK_SIZE as usize];
    let mut put = |at: u32, value: u64| bytes[at as usize..at as usize + 8].copy_from_slice(&value.to_le_bytes());
    put(STOP, stop);
    put(OBJECT, object);
    // The whole address: the 64-bit stub calls through all 8 bytes (#271).
    put(CALLBACK, callback);
    put(CONTEXT, context);
    put(WAIT, wait);
    put(SET_EVENT, set_event);
    bytes[TIMEOUT as usize..TIMEOUT as usize + 4].copy_from_slice(&timeout.to_le_bytes());
    bytes[FLAGS as usize..FLAGS as usize + 4].copy_from_slice(&flags.to_le_bytes());
    if ptr_size == 4 {
        bytes[OBJECT32 as usize..OBJECT32 as usize + 4].copy_from_slice(&(object as u32).to_le_bytes());
    }
    bytes
}

/// RegisterWaitForSingleObject(&wait, object, callback, context,
/// timeout, flags): the wait's handle (its block), or `None`.
pub fn register<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, object: u32, callback: u64, context: u64, timeout: u32, flags: u32) -> Option<u32> {
    let code = stub(ctx, memory)?;
    let wait = crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", "WaitForMultipleObjects")?;
    let set_event = crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", "SetEvent")?;
    let block = ctx.shared.borrow_mut().heap.alloc(BLOCK_SIZE)?;
    let stop = call(ctx, memory, "CreateEventW", &[0, 1, 0, 0]);
    let bytes = block_bytes(memory.ptr_size(), [u64::from(stop), u64::from(object), callback, u64::from(wait), u64::from(set_event)], context, timeout, flags);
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

    /// What the 32-bit stub called, run under Unicorn with `waits` the
    /// results its WaitForMultipleObjects gives in turn: each call's
    /// arguments, and ESP's distance from where it started once it
    /// returned (to `hlt`).
    #[cfg(feature = "emulator")]
    fn run_stub32(waits: &[u32], flags: u32, completion: u32) -> (Vec<(&'static str, Vec<u32>)>, u64) {
        use core::cell::RefCell;
        use alloc::rc::Rc;
        use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterX86 as Reg, Unicorn};
        const CODE: u64 = 0x10000;
        const WAIT_FN: u64 = 0x11000;
        const CALLBACK_FN: u64 = 0x11100;
        const SET_EVENT_FN: u64 = 0x11200;
        const RETURN: u64 = 0x11300;
        const BLOCK: u64 = 0x20000;
        const STACK: u64 = 0x40000;
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        for (base, size) in [(CODE, 0x10000), (BLOCK, 0x1000), (STACK, 0x1000)] {
            uc.mem_map(base, size, Prot::ALL).unwrap();
        }
        uc.mem_write(CODE, &STUB32).unwrap();
        // The functions: `ret n` (stdcall), each call recorded by a hook.
        uc.mem_write(WAIT_FN, &[0xC2, 0x10, 0x00]).unwrap();
        uc.mem_write(CALLBACK_FN, &[0xC2, 0x08, 0x00]).unwrap();
        uc.mem_write(SET_EVENT_FN, &[0xC2, 0x04, 0x00]).unwrap();
        uc.mem_write(RETURN, &[0xF4]).unwrap();
        let mut block = block_bytes(4, [0x111, 0x222, CALLBACK_FN, WAIT_FN, SET_EVENT_FN], 0xC0FFEE, 500, flags);
        // UnregisterWaitEx's event, handed to the thread.
        block[COMPLETION as usize..COMPLETION as usize + 4].copy_from_slice(&completion.to_le_bytes());
        uc.mem_write(BLOCK, &block).unwrap();
        let calls: Rc<RefCell<Vec<(&'static str, Vec<u32>)>>> = Rc::default();
        let results: Rc<RefCell<Vec<u32>>> = Rc::new(RefCell::new(waits.iter().rev().copied().collect()));
        for (at, name, count) in [(WAIT_FN, "wait", 4), (CALLBACK_FN, "callback", 2), (SET_EVENT_FN, "set_event", 1)] {
            let calls = calls.clone();
            let results = results.clone();
            uc.add_code_hook(at, at, move |uc, _, _| {
                let sp = uc.reg_read(Reg::ESP).unwrap();
                let mut bytes = vec![0u8; 4 * count];
                uc.mem_read(sp + 4, &mut bytes).unwrap();
                let args = bytes.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
                calls.borrow_mut().push((name, args));
                if name == "wait" {
                    let result = results.borrow_mut().pop().unwrap_or(0);
                    uc.reg_write(Reg::EAX, u64::from(result)).unwrap();
                } else {
                    // Callees may change the scratch registers.
                    uc.reg_write(Reg::EAX, 0xDEAD).unwrap();
                    uc.reg_write(Reg::ECX, 0xDEAD).unwrap();
                    uc.reg_write(Reg::EDX, 0xDEAD).unwrap();
                }
            })
            .unwrap();
        }
        // The thread's start: its return address, then its argument.
        let sp = STACK + 0x800;
        let mut frame = (RETURN as u32).to_le_bytes().to_vec();
        frame.extend((BLOCK as u32).to_le_bytes());
        uc.mem_write(sp, &frame).unwrap();
        uc.reg_write(Reg::ESP, sp).unwrap();
        uc.reg_write(Reg::EBX, 0x5EB).unwrap();
        uc.emu_start(CODE, RETURN, 0, 10_000).unwrap();
        assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 0x5EB, "EBX kept");
        assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 0);
        let mut left = [0u8; 4];
        uc.mem_read(BLOCK + COMPLETION as u64, &mut left).unwrap();
        assert_eq!(u32::from_le_bytes(left), EXITED);
        let calls = calls.borrow().clone();
        (calls, uc.reg_read(Reg::ESP).unwrap() - sp)
    }

    #[cfg(feature = "emulator")]
    #[test]
    fn a_32_bit_wait_calls_back_each_time_until_it_is_stopped() {
        // A 32-bit program's callback never ran: its wait had no thread
        // (#237). Signalled, timed out, then stopped (the stop event, 0).
        let (calls, popped) = run_stub32(&[1, 0x102, 0], 0, 0x333);
        // WaitForMultipleObjects(2, the block's handles, FALSE, timeout).
        let wait = ("wait", vec![2, 0x20000, 0, 500]);
        assert_eq!(
            calls,
            [
                wait.clone(),
                ("callback", vec![0xC0FFEE, 0]),
                wait.clone(),
                ("callback", vec![0xC0FFEE, 1]),
                wait,
                ("set_event", vec![0x333]),
            ]
        );
        assert_eq!(popped, 8, "the return address and the block: ret 4");
    }

    #[cfg(feature = "emulator")]
    #[test]
    fn a_32_bit_wait_executed_once_calls_back_once() {
        let (calls, _) = run_stub32(&[1, 1], EXECUTE_ONLY_ONCE, 0);
        assert_eq!(calls, [("wait", vec![2, 0x20000, 0, 500]), ("callback", vec![0xC0FFEE, 0])], "no completion event to set");
    }

    #[cfg(feature = "emulator")]
    #[test]
    fn a_64_bit_wait_calls_a_callback_above_4_gib_at_its_whole_address() {
        // #271: RegisterWaitForSingleObject kept the low 32 bits of the
        // callback; the stub calls through all 8 bytes of the block's slot.
        use core::cell::RefCell;
        use alloc::rc::Rc;
        use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterX86 as Reg, Unicorn};
        const CODE: u64 = 0x10000;
        const WAIT_FN: u64 = 0x11000;
        const SET_EVENT_FN: u64 = 0x11200;
        const RETURN: u64 = 0x11300;
        const BLOCK: u64 = 0x20000;
        const STACK: u64 = 0x40000;
        const HIGH: u64 = 0x1_2345_6000;
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        // The low half of HIGH is mapped too, with code of its own: a call
        // cut to it would run there.
        for (base, size) in [(CODE, 0x10000), (BLOCK, 0x1000), (STACK, 0x1000), (HIGH, 0x1000), (HIGH & 0xFFFF_FFFF, 0x1000)] {
            uc.mem_map(base, size, Prot::ALL).unwrap();
        }
        uc.mem_write(CODE, &STUB).unwrap();
        for at in [WAIT_FN, SET_EVENT_FN, HIGH, HIGH & 0xFFFF_FFFF] {
            uc.mem_write(at, &[0xC3]).unwrap(); // ret
        }
        uc.mem_write(RETURN, &[0xF4]).unwrap();
        let block = block_bytes(8, [0x111, 0x222, HIGH, WAIT_FN, SET_EVENT_FN], 0x1_0000_0042, 500, EXECUTE_ONLY_ONCE);
        uc.mem_write(BLOCK, &block).unwrap();
        let calls: Rc<RefCell<Vec<(u64, u64, u64)>>> = Rc::default();
        for at in [HIGH, HIGH & 0xFFFF_FFFF] {
            let calls = calls.clone();
            uc.add_code_hook(at, at, move |uc, address, _| {
                let (rcx, rdx) = (uc.reg_read(Reg::RCX).unwrap(), uc.reg_read(Reg::RDX).unwrap());
                calls.borrow_mut().push((address, rcx, rdx));
            })
            .unwrap();
        }
        // WaitForMultipleObjects: the object (1) is signalled.
        uc.add_code_hook(WAIT_FN, WAIT_FN, |uc, _, _| uc.reg_write(Reg::RAX, 1).unwrap()).unwrap();
        let sp = STACK + 0x800;
        uc.mem_write(sp, &RETURN.to_le_bytes()).unwrap();
        uc.reg_write(Reg::RSP, sp).unwrap();
        uc.reg_write(Reg::RCX, BLOCK).unwrap();
        uc.emu_start(CODE, RETURN, 0, 10_000).unwrap();
        assert_eq!(*calls.borrow(), [(HIGH, 0x1_0000_0042, 0)], "the callback, whole, with its context and fired = FALSE");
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
        let block = block_bytes(4, [u64::from(stop), 0x222, 0x1234, 0x7000_0010, 0x7000_0014], 0, u32::MAX, 0);
        memory.write_bytes(wait, &block).unwrap();
        memory.write_u32(wait + THREAD, thread).unwrap();
        let done = 0x5000_000C;
        ctx.shared.borrow_mut().sync.objects.insert(done, Object::Event { manual: true, signaled: false });
        assert!(unregister(&ctx, &mut memory, wait, done));
        assert!(signaled(&ctx, stop), "the wait's thread is told to stop");
        assert!(!signaled(&ctx, done), "the thread sets it on its way out");
        assert_eq!(memory.read_u32(wait + COMPLETION), Some(done));
        assert!(!unregister(&ctx, &mut memory, wait, done), "no longer a wait");
    }

    #[test]
    fn a_32_bit_block_has_its_handles_side_by_side() {
        // WaitForMultipleObjects reads an array of 4-byte handles in a
        // 32-bit process: the object right after the stop event.
        let narrow = block_bytes(4, [0x111, 0x222, 0x1234, 0x7000_0010, 0x7000_0014], 0xC0FFEE, 500, 8);
        let at = |offset: u32| u32::from_le_bytes(narrow[offset as usize..offset as usize + 4].try_into().unwrap());
        assert_eq!((at(STOP), at(OBJECT32)), (0x111, 0x222));
        assert_eq!((at(CALLBACK), at(CONTEXT), at(TIMEOUT), at(FLAGS)), (0x1234, 0xC0FFEE, 500, 8));
        assert_eq!((at(WAIT), at(SET_EVENT), at(COMPLETION)), (0x7000_0010, 0x7000_0014, 0));
        // A 64-bit process's handles are 8 bytes apart.
        let wide = block_bytes(8, [0x111, 0x222, 0x1234, 0x7000_0010, 0x7000_0014], 0xC0FFEE, 500, 8);
        assert_eq!(&wide[0..16], &[0x11, 1, 0, 0, 0, 0, 0, 0, 0x22, 2, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn the_32_bit_stub_jumps_land_on_instructions() {
        let target = |at: usize| (at as isize + 2 + STUB32[at + 1] as i8 as isize) as usize;
        // je timed_out, jne done, jmp call, jz again, jz out.
        assert_eq!(target(21), 30);
        assert_eq!(target(24), 48);
        assert_eq!(target(28), 35);
        assert_eq!(target(46), 5);
        assert_eq!(target(58), 64);
        assert_eq!(&STUB32[5..8], &[0xFF, 0x73, TIMEOUT as u8], "again: push dword [ebx + timeout]");
        assert_eq!(STUB32[30], 0xBA, "timed_out: mov edx, 1");
        assert_eq!(STUB32[35], 0x52, "call: push edx");
        assert_eq!(&STUB32[48..53], &[0xB9, EXITED as u8, 0, 0, 0], "done: mov ecx, EXITED");
        assert_eq!(STUB32[64], 0x5B, "out: pop ebx");
        assert_eq!(STUB32[15], WAIT as u8);
        assert_eq!(STUB32[38], CONTEXT as u8);
        assert_eq!(STUB32[41], CALLBACK as u8);
        assert_eq!(STUB32[44], FLAGS as u8);
        assert_eq!(STUB32[55], COMPLETION as u8);
        assert_eq!(STUB32[63], SET_EVENT as u8);
        assert_eq!(&STUB32[67..], &[0xC2, 0x04, 0x00], "ret 4: the thread's argument");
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
