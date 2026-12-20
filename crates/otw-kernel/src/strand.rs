//! Host stacks for guest threads on the headless runner (#489).
//!
//! The runner runs a process's threads on one host thread and one CPU
//! (Unicorn engine), one at a time. They used to share the host thread's
//! one stack too: a thread given the CPU ran nested over the thread that
//! gave it, which went on only once the one over it had returned. A thread
//! that waited inside a callback (a window procedure, an APC, a `__finally`:
//! Rust frames of OTW's between its guest code and the bottom of the stack)
//! could not return, so it kept every thread under it from running; if it
//! waited for one of those, it waited for good.
//!
//! A *strand* is a host stack of a guest thread's own. The thread's calls,
//! and the callbacks inside them, run on it; when the thread gives the CPU
//! up it *parks*: the host thread leaves the strand's stack as it is and
//! goes on with the stack of whoever resumed the strand ([`Strand::resume`]
//! returns there). Resumed again, the strand goes on after its
//! [`Handle::park`]. Nothing is nested over a parked strand, so nothing
//! waits for it to return.
//!
//! Strands are stacks, not threads: all of a process's strands run on the
//! host thread that runs the process, one at a time, and change only at
//! `resume` and `park`. So the subsystem's state (`Rc`, `RefCell`,
//! `thread_local!`) is touched by one stack at a time on one host thread,
//! as before; nothing needs to be `Send`, and no lock changes hands.
//!
//! What a strand may not do: unwind (a panic) past its first frame (it
//! aborts instead, as a panic in a Unicorn hook does), or be freed while
//! parked with frames on it (the frames' destructors would not run: a
//! strand dropped so leaks its stack, and says so). The runner ends every
//! strand before its process goes (`cpu::drain_strands`).
//!
//! Hosts: x86-64 and AArch64 with the System V / AAPCS64 calling
//! conventions (Linux, macOS). A Windows host needs its own stack switch
//! (fibers: the thread block's stack bounds change with the stack); the
//! runner on Windows is #152.

use ::std::cell::Cell;

/// The stack of a strand: 64 MiB of address space (as much as a thread on a
/// CPU of its own gets, `cpu::spawn_worker`), committed as it is touched,
/// over a guard page.
pub const STACK_SIZE: usize = 64 << 20;

const GUARD: usize = 0x1_0000;

struct Stack {
    base: *mut u8,
    size: usize,
}

impl Stack {
    fn new(size: usize) -> Option<Self> {
        let size = (size + GUARD + 0xFFFF) & !0xFFFF;
        // SAFETY: a new private mapping of its own; nothing else names it.
        let base = unsafe {
            libc::mmap(
                ::std::ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return None;
        }
        // The lowest pages: a fault, not another mapping's memory, when
        // the stack runs out.
        // SAFETY: inside the mapping just made.
        unsafe { libc::mprotect(base, GUARD, libc::PROT_NONE) };
        Some(Self { base: base as *mut u8, size })
    }

    fn top(&self) -> *mut u8 {
        // SAFETY: one past the mapping's end.
        unsafe { self.base.add(self.size) }
    }

    fn holds(&self, address: usize) -> bool {
        (self.base as usize..self.base as usize + self.size).contains(&address)
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        // SAFETY: the mapping made in `new`; no frame is on it (`Strand`'s
        // drop leaks it otherwise).
        unsafe { libc::munmap(self.base as *mut libc::c_void, self.size) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Made, never run.
    Fresh,
    /// On the CPU: the host thread is on its stack, or on the stack of a
    /// strand it resumed.
    Running,
    /// Parked: its frames wait on its stack.
    Parked,
    /// Its body returned: nothing is on its stack.
    Done,
}

struct Control {
    stack: Stack,
    /// The strand's stack pointer while it is parked (its registers are
    /// on its stack under it).
    own: Cell<*mut u8>,
    /// The resumer's stack pointer while the strand runs.
    resumer: Cell<*mut u8>,
    state: Cell<State>,
    body: Cell<Option<Box<dyn FnOnce(Handle)>>>,
}

/// A host stack and what runs on it.
pub struct Strand(::std::mem::ManuallyDrop<Box<Control>>);

/// A strand, named from its own stack: to park it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle(*const Control);

/// Where the host thread's stack pointer is (about).
#[inline(always)]
fn stack_address() -> usize {
    let marker = 0u8;
    ::std::hint::black_box(&marker) as *const u8 as usize
}

impl Strand {
    /// A strand that runs `body` on a stack of `stack_size` bytes when it
    /// is first resumed. None: the host gave no memory for the stack.
    ///
    /// # Safety
    /// `body` runs later, on another stack: what it borrows must live
    /// until the strand is done (its body returned) or is leaked.
    pub unsafe fn new(stack_size: usize, body: Box<dyn FnOnce(Handle)>) -> Option<Self> {
        let stack = Stack::new(stack_size)?;
        let control = Box::new(Control {
            stack,
            own: Cell::new(::std::ptr::null_mut()),
            resumer: Cell::new(::std::ptr::null_mut()),
            state: Cell::new(State::Fresh),
            body: Cell::new(Some(body)),
        });
        // SAFETY: the top of the new stack, written before anything runs
        // on it.
        let sp = unsafe { arch::prepare(control.stack.top(), entry, &*control as *const Control as *mut u8) };
        control.own.set(sp);
        Some(Self(::std::mem::ManuallyDrop::new(control)))
    }

    pub fn handle(&self) -> Handle {
        Handle(&**self.0)
    }

    /// Whether its body has returned.
    pub fn done(&self) -> bool {
        self.0.state.get() == State::Done
    }

    /// Whether it waits to go on (or to start).
    pub fn parked(&self) -> bool {
        matches!(self.0.state.get(), State::Fresh | State::Parked)
    }

    /// Run the strand, from where it parked (or from its start), until it
    /// parks again or its body returns. Whether its body returned.
    ///
    /// Panics if the strand is running (it, or a strand it resumed, called
    /// this) or done: it has nowhere to go on from.
    pub fn resume(&mut self) -> bool {
        let control: &Control = &self.0;
        assert!(self.parked(), "a strand that is {:?} cannot be resumed", control.state.get());
        assert!(!control.stack.holds(stack_address()), "a strand resumed from its own stack");
        control.state.set(State::Running);
        // SAFETY: `own` is the stack pointer `prepare` or the strand's last
        // `park` left, on a stack nothing else has run on since; the
        // resumer's registers are kept on this stack until the strand
        // switches back.
        unsafe { arch::switch(control.resumer.as_ptr(), control.own.get()) };
        debug_assert!(matches!(control.state.get(), State::Parked | State::Done));
        self.done()
    }
}

impl Drop for Strand {
    fn drop(&mut self) {
        if matches!(self.0.state.get(), State::Fresh | State::Done) {
            // SAFETY: dropped once, here; no frame is on its stack.
            unsafe { ::std::mem::ManuallyDrop::drop(&mut self.0) };
        } else {
            // Frames wait on its stack, and name its control block:
            // freed, they would be read again if anything ever resumed
            // them, and their destructors never run either way. Keep the
            // memory.
            eprintln!("[strand] a parked host stack is dropped with frames on it: leaked");
        }
    }
}

impl Handle {
    /// Whether the host thread is on this strand's stack now.
    pub fn on_stack(&self) -> bool {
        // SAFETY: a handle is used only while its strand lives (the
        // runner keeps the strand until it is done).
        unsafe { &*self.0 }.stack.holds(stack_address())
    }

    /// Give the CPU back to whoever resumed this strand; returns when the
    /// strand is resumed again. Called from the strand's own stack only.
    pub fn park(&self) {
        // SAFETY: as in `on_stack`.
        let control = unsafe { &*self.0 };
        assert!(control.state.get() == State::Running && self.on_stack(), "a strand parked from a stack that is not its own");
        control.state.set(State::Parked);
        // SAFETY: the resumer's stack pointer, kept when it resumed this
        // strand; it has not run since.
        unsafe { arch::switch(control.own.as_ptr(), control.resumer.get()) };
        debug_assert!(control.state.get() == State::Running);
    }
}

/// The first frame on a strand's stack.
extern "C" fn entry(control: *mut u8) -> ! {
    // SAFETY: the strand's control block, which outlives its stack's use.
    let control = unsafe { &*(control as *const Control) };
    if let Some(body) = control.body.take() {
        // A panic may not leave the strand: there is no frame of Rust's
        // under this one to unwind into.
        let finished = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| body(Handle(control))));
        if finished.is_err() {
            eprintln!("[strand] a panic reached the bottom of a thread's host stack");
            ::std::process::abort();
        }
    }
    control.state.set(State::Done);
    // SAFETY: as in `Handle::park`; nothing resumes a strand that is done.
    unsafe { arch::switch(control.own.as_ptr(), control.resumer.get()) };
    ::std::process::abort();
}

#[cfg(all(target_arch = "x86_64", unix))]
mod arch {
    /// Keep the callee-saved registers on the current stack, its stack
    /// pointer in `*from`, and go on with the stack pointer `to` (a stack
    /// left by this function, or made by `prepare`).
    #[unsafe(naked)]
    pub unsafe extern "C" fn switch(from: *mut *mut u8, to: *mut u8) {
        core::arch::naked_asm!(
            "push rbp",
            "push rbx",
            "push r12",
            "push r13",
            "push r14",
            "push r15",
            "sub rsp, 8",
            "stmxcsr [rsp]",
            "fnstcw [rsp + 4]",
            "mov [rdi], rsp",
            "mov rsp, rsi",
            "ldmxcsr [rsp]",
            "fldcw [rsp + 4]",
            "add rsp, 8",
            "pop r15",
            "pop r14",
            "pop r13",
            "pop r12",
            "pop rbx",
            "pop rbp",
            "ret",
        )
    }

    /// Where a new strand starts: `r12` holds its first function, `r13`
    /// that function's argument (`prepare`).
    #[unsafe(naked)]
    unsafe extern "C" fn start() {
        core::arch::naked_asm!("mov rdi, r13", "xor ebp, ebp", "call r12", "ud2")
    }

    /// Lay out a new stack under `top` so that `switch` to the stack
    /// pointer returned calls `entry(argument)`.
    pub unsafe fn prepare(top: *mut u8, entry: extern "C" fn(*mut u8) -> !, argument: *mut u8) -> *mut u8 {
        let top = (top as usize & !0xF) as *mut usize;
        // From the top: `start` as the return address, rbp, rbx, r12,
        // r13, r14, r15, then MXCSR and the x87 control word. After the
        // `ret` the stack pointer is at `top`, 16-byte aligned as before
        // a call.
        let frame: [usize; 8] = [
            0x037F_0000_1F80, // MXCSR 0x1F80, FPU control word 0x037F
            0,                // r15
            0,                // r14
            argument as usize, // r13
            entry as *const () as usize, // r12
            0,                // rbx
            0,                // rbp
            start as *const () as usize,
        ];
        let sp = top.sub(frame.len());
        core::ptr::copy_nonoverlapping(frame.as_ptr(), sp, frame.len());
        sp as *mut u8
    }
}

#[cfg(all(target_arch = "aarch64", unix))]
mod arch {
    /// As the x86-64 one: x19-x30 and d8-d15 are kept on the stack left.
    #[unsafe(naked)]
    pub unsafe extern "C" fn switch(from: *mut *mut u8, to: *mut u8) {
        core::arch::naked_asm!(
            "sub sp, sp, #160",
            "stp x19, x20, [sp, #0]",
            "stp x21, x22, [sp, #16]",
            "stp x23, x24, [sp, #32]",
            "stp x25, x26, [sp, #48]",
            "stp x27, x28, [sp, #64]",
            "stp x29, x30, [sp, #80]",
            "stp d8, d9, [sp, #96]",
            "stp d10, d11, [sp, #112]",
            "stp d12, d13, [sp, #128]",
            "stp d14, d15, [sp, #144]",
            "mov x9, sp",
            "str x9, [x0]",
            "mov sp, x1",
            "ldp x19, x20, [sp, #0]",
            "ldp x21, x22, [sp, #16]",
            "ldp x23, x24, [sp, #32]",
            "ldp x25, x26, [sp, #48]",
            "ldp x27, x28, [sp, #64]",
            "ldp x29, x30, [sp, #80]",
            "ldp d8, d9, [sp, #96]",
            "ldp d10, d11, [sp, #112]",
            "ldp d12, d13, [sp, #128]",
            "ldp d14, d15, [sp, #144]",
            "add sp, sp, #160",
            "ret",
        )
    }

    /// Where a new strand starts: `x19` holds its first function, `x20`
    /// that function's argument (`prepare`).
    #[unsafe(naked)]
    unsafe extern "C" fn start() {
        core::arch::naked_asm!("mov x0, x20", "mov x29, #0", "mov x30, #0", "blr x19", "brk #1")
    }

    /// Lay out a new stack under `top` so that `switch` to the stack
    /// pointer returned calls `entry(argument)`.
    pub unsafe fn prepare(top: *mut u8, entry: extern "C" fn(*mut u8) -> !, argument: *mut u8) -> *mut u8 {
        let top = (top as usize & !0xF) as *mut usize;
        let mut frame = [0usize; 20];
        frame[0] = entry as *const () as usize; // x19
        frame[1] = argument as usize; // x20
        frame[11] = start as *const () as usize; // x30
        let sp = top.sub(frame.len());
        core::ptr::copy_nonoverlapping(frame.as_ptr(), sp, frame.len());
        sp as *mut u8
    }
}

#[cfg(not(any(all(target_arch = "x86_64", unix), all(target_arch = "aarch64", unix))))]
mod arch {
    compile_error!("the runner's host stacks (strand.rs) are written for x86-64 and AArch64 Unix hosts; a Windows host needs fibers here (#152)");
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::std::{cell::RefCell, rc::Rc};

    fn strand(body: impl FnOnce(Handle) + 'static) -> Strand {
        // SAFETY: the bodies own what they use (`'static`).
        unsafe { Strand::new(1 << 20, Box::new(body)) }.expect("a stack")
    }

    #[test]
    fn a_strand_runs_until_it_parks_and_goes_on_from_there() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let mut s = strand(move |me| {
            log.borrow_mut().push("started");
            me.park();
            log.borrow_mut().push("went on");
            me.park();
            log.borrow_mut().push("ended");
        });
        assert!(s.parked() && !s.done());
        assert!(!s.resume());
        seen.borrow_mut().push("resumer 1");
        assert!(!s.resume());
        seen.borrow_mut().push("resumer 2");
        assert!(s.resume());
        assert!(s.done());
        assert_eq!(*seen.borrow(), ["started", "resumer 1", "went on", "resumer 2", "ended"]);
    }

    /// The pinning the strands remove: two threads each parked inside a
    /// call (frames of their own on their stacks) go on in any order,
    /// not only last parked first.
    #[test]
    fn strands_parked_deep_in_calls_go_on_in_any_order() {
        fn deep(me: Handle, depth: u32, log: &RefCell<Vec<(u32, u32)>>, id: u32) -> u64 {
            let mut local = [depth as u64; 64];
            let below = if depth == 0 {
                me.park();
                log.borrow_mut().push((id, depth));
                0
            } else {
                deep(me, depth - 1, log, id)
            };
            local[0] += below;
            ::std::hint::black_box(local.iter().sum::<u64>())
        }
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut strands: Vec<Strand> = (0..4u32)
            .map(|id| {
                let log = log.clone();
                strand(move |me| {
                    let sum = deep(me, 100 + id, &log, id);
                    log.borrow_mut().push((id, sum as u32));
                })
            })
            .collect();
        for s in &mut strands {
            assert!(!s.resume());
        }
        // First parked, first resumed: impossible on one stack.
        for s in &mut strands {
            assert!(s.resume());
        }
        let seen: Vec<u32> = log.borrow().iter().map(|&(id, _)| id).collect();
        assert_eq!(seen, [0, 0, 1, 1, 2, 2, 3, 3]);
    }

    #[test]
    fn a_strand_resumes_another_and_gets_the_cpu_back_when_that_one_parks() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let inner_log = log.clone();
        let mut inner = strand(move |me| {
            inner_log.borrow_mut().push("inner 1");
            me.park();
            inner_log.borrow_mut().push("inner 2");
        });
        let outer_log = log.clone();
        let mut outer = strand(move |me| {
            outer_log.borrow_mut().push("outer 1");
            assert!(!inner.resume());
            outer_log.borrow_mut().push("outer 2");
            me.park();
            assert!(inner.resume());
            outer_log.borrow_mut().push("outer 3");
        });
        assert!(!outer.resume());
        log.borrow_mut().push("root");
        assert!(outer.resume());
        assert_eq!(*log.borrow(), ["outer 1", "inner 1", "outer 2", "root", "inner 2", "outer 3"]);
    }

    #[test]
    fn floating_point_and_callee_saved_state_survive_a_switch() {
        let mut s = strand(|me| {
            let mut x = 1.5f64;
            for _ in 0..3 {
                x = ::std::hint::black_box(x) * 2.0;
                me.park();
            }
            assert_eq!(x, 12.0);
        });
        let mut y = 0.25f64;
        while !s.resume() {
            y = ::std::hint::black_box(y) + 0.5;
        }
        assert_eq!(y, 1.75);
    }

    #[test]
    fn a_strand_never_run_and_one_that_ended_free_their_stacks() {
        let kept = Rc::new(());
        let held = kept.clone();
        let never = strand(move |_| drop(held));
        drop(never);
        assert_eq!(Rc::strong_count(&kept), 1);
        let held = kept.clone();
        let mut ran = strand(move |_| drop(held));
        assert!(ran.resume());
        drop(ran);
        assert_eq!(Rc::strong_count(&kept), 1);
    }

    #[test]
    fn a_parked_strand_dropped_keeps_what_its_frames_hold() {
        let kept = Rc::new(());
        let held = kept.clone();
        let mut s = strand(move |me| {
            let _held = held;
            me.park();
        });
        assert!(!s.resume());
        drop(s);
        // Leaked with its frames: never freed under them.
        assert_eq!(Rc::strong_count(&kept), 2);
    }

    #[test]
    #[should_panic(expected = "cannot be resumed")]
    fn a_strand_that_ended_cannot_be_resumed() {
        let mut s = strand(|_| {});
        assert!(s.resume());
        s.resume();
    }

    #[test]
    fn many_strands_come_and_go() {
        for round in 0..2000u32 {
            let mut s = strand(move |me| {
                if round % 2 == 0 {
                    me.park();
                }
            });
            while !s.resume() {}
        }
    }
}
