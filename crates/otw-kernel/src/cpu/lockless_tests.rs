//! Calls answered without the process's lock on a CPU of its own
//! (#2372): the hook asks the subsystem's answerer before it takes the
//! lock, a 32-bit and a 64-bit program get the answer where the call
//! with the lock leaves it, whatever else waits for the thread sends
//! the call the usual way, and an unmap on another CPU waits for a call
//! that uses the memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::lockless::{Answer, Calls as Answers, Memory, NOT_HANDLED};
use crate::memory::ApiOutcome;
use crate::pe::ImportName;
use crate::syscall::Args;
use std::sync::atomic::AtomicUsize;

const CODE: u64 = 0x0040_0000;
/// A 64-bit program's stack and the place its call writes: above 4 GiB,
/// nothing mapped at their low halves.
const STACK64: u64 = 0x8_0000_0000;
const OUT64: u64 = 0x9_0000_0000;
const STACK32: u64 = 0x0050_0000;
const OUT32: u64 = 0x0060_0000;
/// Where the programs leave what the calls returned.
const KEPT: u64 = CODE + 0x800;
/// What `Clock` writes at its argument, and `Wide` returns.
const STAMP: u64 = 0x0123_4567_89AB_CDEF;
const WIDE: u64 = 0x1122_3344_5566_7788;
/// The thread these tests' CPUs run: no other test's (what is asked of a
/// thread, TerminateThread, is kept by its id for the whole machine).
const THREAD: u32 = 0x2372_0001;
/// The codes of the two calls answered without the lock.
const CLOCK: u8 = 1;
const WIDE_CALL: u8 = 2;

/// `Clock(&out)` through its thunk, then RAX and RSP kept at [`KEPT`].
fn program64(out: u64) -> Vec<u8> {
    let mut code = vec![0x48, 0x83, 0xEC, 0x28]; // sub rsp, 0x28
    code.extend([0x48, 0xB9]); // mov rcx, out
    code.extend(out.to_le_bytes());
    code.extend([0xB8, 0x00, 0x00, 0x00, 0x70]); // mov eax, THUNK_BASE
    code.extend([0xFF, 0xD0]); // call rax
    code.extend([0x48, 0xBA]); // mov rdx, KEPT
    code.extend(KEPT.to_le_bytes());
    code.extend([0x48, 0x89, 0x02]); // mov [rdx], rax
    code.extend([0x48, 0x89, 0x62, 0x08]); // mov [rdx+8], rsp
    code.extend([0x48, 0x83, 0xC4, 0x28, 0xC3]); // add rsp, 0x28; ret
    code
}

/// `Clock(&out)` (stdcall, one argument), EAX and ESP kept; then
/// `Wide(1, 2)` (two arguments), EAX, EDX and ESP kept.
fn program32(out: u32) -> Vec<u8> {
    let kept = |at: u32| (KEPT as u32 + at).to_le_bytes();
    let mut code = vec![0x68]; // push out
    code.extend(out.to_le_bytes());
    code.extend([0xB8, 0x00, 0x00, 0x00, 0x70, 0xFF, 0xD0]); // mov eax, THUNK_BASE; call eax
    code.push(0xA3); // mov [KEPT], eax
    code.extend(kept(0));
    code.extend([0x89, 0x25]); // mov [KEPT+4], esp
    code.extend(kept(4));
    code.extend([0x6A, 0x02, 0x6A, 0x01]); // push 2; push 1
    code.extend([0xB8, iat::THUNK_STRIDE as u8, 0x00, 0x00, 0x70, 0xFF, 0xD0]); // mov eax, the next thunk; call eax
    code.push(0xA3); // mov [KEPT+8], eax
    code.extend(kept(8));
    code.extend([0x89, 0x15]); // mov [KEPT+12], edx
    code.extend(kept(12));
    code.extend([0x89, 0x25]); // mov [KEPT+16], esp
    code.extend(kept(16));
    code.push(0xC3); // ret
    code
}

/// What the test's subsystem counted, and how its answerer is to behave.
#[derive(Default)]
struct Seen {
    /// Calls made the usual way, with the lock (and whether it was held).
    with_lock: AtomicUsize,
    lock_held: AtomicBool,
    /// Calls answered without it, and those it refused.
    answered: AtomicUsize,
    refused: AtomicUsize,
    refuse: AtomicBool,
    /// Run once as the answer, with the call's memory.
    during: Mutex<Option<Box<dyn FnOnce(&mut dyn Memory) -> Option<Answer> + Send>>>,
}

/// The answerer: `Clock(&out)` writes [`STAMP`] and returns 1, `Wide`
/// returns [`WIDE`].
struct Free(Arc<Seen>);

impl Answers for Free {
    fn name(&self, code: u8) -> Option<&'static str> {
        [None, Some("Clock"), Some("Wide")].get(code as usize).copied().flatten()
    }

    fn arg_count(&self, code: u8, x64: bool) -> Option<usize> {
        match code {
            CLOCK => Some(if x64 { 4 } else { 1 }),
            WIDE_CALL => Some(if x64 { 4 } else { 2 }),
            _ => None,
        }
    }

    fn answer(&self, code: u8, _x64: bool, args: &[u64], memory: &mut dyn Memory) -> Option<Answer> {
        let during = self.0.during.lock().unwrap().take();
        let refused = self.0.refuse.load(Ordering::SeqCst);
        let answer = match (code, during) {
            (_, Some(during)) => during(memory),
            _ if refused => None,
            (CLOCK, _) => memory.write(args[0], &STAMP.to_le_bytes()).map(|()| Answer { value: 1, wide: false }),
            (WIDE_CALL, _) => (args[..2] == [1, 2]).then_some(Answer { value: WIDE, wide: true }),
            _ => None,
        };
        let count = if answer.is_some() { &self.0.answered } else { &self.0.refused };
        count.fetch_add(1, Ordering::SeqCst);
        answer
    }
}

/// The subsystem: the same two calls with the lock, `Other` only so.
struct Calls {
    seen: Arc<Seen>,
    lock: Arc<BigLock>,
}

impl SystemCalls for Calls {
    fn arg_count(&self, _dll: &str, name: &ImportName) -> Option<usize> {
        match name.as_str()? {
            "Clock" | "Other" => Some(1),
            "Wide" => Some(2),
            _ => None,
        }
    }

    fn call(&self, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &Args, _caller: u32) -> Option<ApiOutcome> {
        self.seen.with_lock.fetch_add(1, Ordering::SeqCst);
        self.seen.lock_held.store(self.lock.held(), Ordering::SeqCst);
        match name.as_str()? {
            "Clock" | "Other" => {
                let written = memory.write_bytes_at(args.wide(0), &STAMP.to_le_bytes()).is_some();
                Some(ApiOutcome::new(u32::from(written), 1))
            }
            "Wide" => Some(ApiOutcome::wide(WIDE, 2)),
            _ => None,
        }
    }

    fn lockless_code(&self, _dll: &str, name: &ImportName) -> u8 {
        match name.as_str() {
            Some("Clock") => CLOCK,
            Some("Wide") => WIDE_CALL,
            _ => NOT_HANDLED,
        }
    }

    fn lockless_calls(&self) -> Option<Arc<dyn Answers>> {
        Some(Arc::new(Free(self.seen.clone())))
    }
}

/// A CPU of a process whose imports are `Clock`, `Wide` and `Other`.
struct Cpu {
    process: Arc<ProcessShared>,
    uc: Unicorn<'static, ()>,
    state: Rc<RefCell<RunState<'static>>>,
    cursor: Cursor,
    seen: Arc<Seen>,
    x64: bool,
}

impl Cpu {
    fn new(x64: bool, parallel: bool, import: &str) -> Self {
        let process = ProcessShared::new(parallel);
        let mut uc = thread_cpu(x64).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        state.borrow_mut().x64 = x64;
        state.borrow_mut().running = vec![THREAD];
        let cursor = process.space.attach(&mut uc);
        state.borrow_mut().cursor = Some(cursor);
        let flags = state.borrow().flags.clone();
        process.space.register(cursor, uc.get_handle() as usize, flags);
        let (stack, out) = if x64 { (STACK64, OUT64) } else { (STACK32, OUT32) };
        for (at, size) in [(CODE, 0x1000), (stack, 0x1_0000), (out, 0x1000), (THUNK_BASE as u64, 0x1000)] {
            map_in(&mut uc, &state, at, size).unwrap();
        }
        uc.mem_write(THUNK_BASE as u64, &crate::thunk::Width::of(x64, false).page()).unwrap();
        let code = if x64 { program64(out) } else { program32(out as u32) };
        uc.mem_write(CODE, &code).unwrap();
        let entry = |name: &str, thunk_va: u32| iat::IatEntry { dll: "TEST.dll".into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va };
        let iat = iat::Iat::from_entries(vec![entry(import, THUNK_BASE), entry("Wide", THUNK_BASE + iat::THUNK_STRIDE)]);
        let seen = Arc::new(Seen::default());
        let calls: Rc<dyn SystemCalls> = Rc::new(Calls { seen: seen.clone(), lock: process.lock.clone() });
        install_hooks(&mut uc, &state, &iat, calls, THUNK_BASE + 0x1000).unwrap();
        uc.reg_write(if x64 { Reg::RSP } else { Reg::ESP }, stack + 0x8000).unwrap();
        Self { process, uc, state, cursor, seen, x64 }
    }

    /// The program run once: what it kept of its calls' returns, and the
    /// eight bytes its `Clock` wrote. (Both are cleared first.)
    fn run(&mut self) -> (Vec<u8>, Vec<u8>) {
        let out = if self.x64 { OUT64 } else { OUT32 };
        self.uc.mem_write(KEPT, &[0xEE; 24]).unwrap();
        self.uc.mem_write(out, &[0xEE; 8]).unwrap();
        let mut memory = UnicornGuestMemory { uc: &mut self.uc, run: Some(&self.state) };
        memory.call_guest_full(CODE, &[], None, None).expect("the program returned");
        assert_eq!(self.state.borrow().error, None);
        (self.uc.mem_read_as_vec(KEPT, 24).unwrap(), self.uc.mem_read_as_vec(out, 8).unwrap())
    }

    fn counts(&self) -> (usize, usize, usize) {
        (self.seen.with_lock.load(Ordering::SeqCst), self.seen.answered.load(Ordering::SeqCst), self.seen.refused.load(Ordering::SeqCst))
    }
}

impl Drop for Cpu {
    fn drop(&mut self) {
        self.process.space.detach(self.cursor);
    }
}

#[test]
fn a_call_that_needs_nothing_of_the_process_is_answered_without_its_lock_as_with_it() {
    for x64 in [false, true] {
        // (A 32-bit program makes two calls a run, a 64-bit one one.)
        let calls = if x64 { 1 } else { 2 };
        let mut cpu = Cpu::new(x64, true, "Clock");
        // The first call of each import goes the usual way: with the
        // lock, the subsystem is asked what the import is.
        let with_lock = cpu.run();
        assert_eq!(cpu.counts(), (calls, 0, 0), "x64 {x64}");
        assert!(cpu.seen.lock_held.load(Ordering::SeqCst), "x64 {x64}");
        assert_eq!(with_lock.1, STAMP.to_le_bytes(), "x64 {x64}");
        // From then on its calls take no lock, and leave the program's
        // registers, stack and memory as the call with the lock does.
        let (holds, api_calls) = (cpu.process.lock.holds_begun(), cpu.state.borrow().api_calls);
        for round in 1..=3 {
            let without = cpu.run();
            assert_eq!(without, with_lock, "x64 {x64}: what the program found after its calls");
            assert_eq!(cpu.counts(), (calls, round * calls, 0), "x64 {x64}");
        }
        assert_eq!(cpu.process.lock.holds_begun(), holds, "x64 {x64}: the lock was not taken");
        assert_eq!(cpu.state.borrow().api_calls, api_calls + 3 * calls, "x64 {x64}: counted as calls");
        let kept = |at: usize| u64::from_le_bytes(with_lock.0[at..at + 8].try_into().unwrap());
        if x64 {
            // (RAX, and RSP back above the return address: on the stack
            // above 4 GiB, below the callback's frame.)
            assert_eq!(kept(0), 1);
            assert!((STACK64..STACK64 + 0x8000).contains(&kept(8)), "{:#x}", kept(8));
        } else {
            // EAX; ESP with the argument popped; then EDX:EAX of the
            // 64-bit result and ESP with two popped: where it began.
            let word = |at: usize| u32::from_le_bytes(with_lock.0[at..at + 4].try_into().unwrap());
            assert_eq!(word(0), 1);
            assert_eq!((u64::from(word(12)) << 32) | u64::from(word(8)), WIDE);
            assert_eq!(word(4), word(16), "each call popped its own arguments");
        }
    }
}

#[test]
fn a_call_the_answerer_refuses_or_does_not_know_goes_the_usual_way() {
    for x64 in [false, true] {
        let calls = if x64 { 1 } else { 2 };
        // Refused (a pointer it may not use, a thread to wake): the same
        // call is made with the lock, nothing done twice.
        let mut cpu = Cpu::new(x64, true, "Clock");
        let first = cpu.run();
        cpu.seen.refuse.store(true, Ordering::SeqCst);
        assert_eq!(cpu.run(), first, "x64 {x64}");
        assert_eq!(cpu.counts(), (2 * calls, 0, calls), "x64 {x64}: asked, refused, made with the lock");
        cpu.seen.refuse.store(false, Ordering::SeqCst);
        assert_eq!(cpu.run(), first, "x64 {x64}");
        assert_eq!(cpu.counts(), (2 * calls, calls, calls), "x64 {x64}");
        // An import that is none of those calls: always with the lock.
        let mut other = Cpu::new(x64, true, "Other");
        for round in 1..=3 {
            assert_eq!(other.run(), first, "x64 {x64}");
            assert_eq!(other.seen.with_lock.load(Ordering::SeqCst), round * calls - (round - 1) * (calls - 1), "x64 {x64}: `Other` each time");
        }
        // A process whose threads take turns on one CPU: every call.
        let mut turns = Cpu::new(x64, false, "Clock");
        for round in 1..=3 {
            assert_eq!(turns.run(), first, "x64 {x64}");
            assert_eq!(turns.counts(), (round * calls, 0, 0), "x64 {x64}");
        }
    }
}

#[test]
fn whatever_else_waits_for_the_thread_sends_its_call_the_usual_way() {
    let process = ProcessShared::new(true);
    let mut state = RunState::new(process.clone());
    state.running = vec![THREAD];
    let never = || false;
    assert!(undisturbed(&state, 0x7000, never));
    // A stop asked of the CPU (an unmap's barrier, SuspendThread,
    // TerminateThread, the process's end): taken with the lock.
    for flag in [&state.flags.stop, &state.flags.interrupt, &process.ending, &process.dump_due] {
        flag.store(true, Ordering::SeqCst);
        assert!(!undisturbed(&state, 0x7000, never));
        flag.store(false, Ordering::SeqCst);
    }
    // A callback's level the thread left without returning (#459): its
    // stack pointer is back at or above where the level began.
    state.levels.push(0x8000);
    assert!(undisturbed(&state, 0x7FF8, never), "inside the level");
    assert!(!undisturbed(&state, 0x8000, never) && !undisturbed(&state, 0x9000, never));
    state.levels.clear();
    state.yielding = true;
    assert!(!undisturbed(&state, 0x7000, never));
    state.yielding = false;
    state.thread_signal = Some(ThreadSignal::Exit(0));
    assert!(!undisturbed(&state, 0x7000, never));
    state.thread_signal = None;
    // The first thread: an exit another thread asked for, and the host's
    // window when it is due its events. Not a thread on another CPU.
    *process.exit_request.lock().unwrap() = Some(3);
    assert!(!undisturbed(&state, 0x7000, never));
    state.worker = true;
    assert!(undisturbed(&state, 0x7000, never));
    state.worker = false;
    *process.exit_request.lock().unwrap() = None;
    assert!(undisturbed(&state, 0x7000, || true), "no window to serve");
    state.pump = Some(Box::new(|_| {}));
    assert!(!undisturbed(&state, 0x7000, || true), "the window is due");
    assert!(undisturbed(&state, 0x7000, never));
}

#[test]
fn only_a_process_with_cpus_of_its_own_and_no_trace_of_every_call_goes_without_the_lock() {
    assert!(enabled(&ProcessShared::new(true), false));
    assert!(!enabled(&ProcessShared::new(false), false), "its threads take turns: no one waits for the lock");
    assert!(!enabled(&ProcessShared::new(true), true), "OTW_TRACE_API names every call");
    let recorded = ProcessShared::new(true);
    *recorded.recent.lock().unwrap() = Some(crate::recent::Recent::new(4));
    assert!(!enabled(&recorded, false), "OTW_LAST_CALLS keeps every call");
    // An import is looked at once, with the lock; what the subsystem
    // does not name, and a slot past the thunks, never go without it.
    let seen = Arc::new(Seen::default());
    let process = ProcessShared::new(true);
    let subsystem = Calls { seen, lock: process.lock.clone() };
    let entry = |name: &str| iat::IatEntry { dll: "TEST.dll".into(), name: ImportName::ByName(name.into()), slot_va: 0, thunk_va: THUNK_BASE };
    assert!(process.lockless.known(0).is_none(), "not looked at yet");
    process.lockless.learn(0, 4, &subsystem, &entry("Clock"));
    process.lockless.learn(1, 4, &subsystem, &entry("Other"));
    process.lockless.learn(9, 4, &subsystem, &entry("Clock"));
    assert_eq!(process.lockless.known(0).map(|(code, _)| code), Some(CLOCK));
    assert!(process.lockless.known(1).is_none() && process.lockless.known(2).is_none() && process.lockless.known(9).is_none());
    // (Kept as first learnt: a thunk is one import for good.)
    process.lockless.learn(0, 4, &subsystem, &entry("Other"));
    assert_eq!(process.lockless.known(0).map(|(code, _)| code), Some(CLOCK));
}

/// Waits for `ready` without a clock, and not for good: a thread that
/// never comes fails the test instead of hanging it.
fn until(ready: impl Fn() -> bool) {
    for _ in 0..200_000_000u64 {
        if ready() {
            return;
        }
        std::thread::yield_now();
    }
    panic!("the other thread never came");
}

/// Another CPU of `process`, on a thread of its own, unmaps the page at
/// `at`; `unmapped` is set once its unmap has returned.
fn unmap_on_another_cpu(process: Arc<ProcessShared>, at: u64, unmapped: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut other = thread_cpu(true).unwrap();
        let mut cursor = process.space.attach(&mut other);
        assert!(process.space.unmap(&mut other, &mut cursor, at, 0x1000));
        unmapped.store(true, Ordering::SeqCst);
        process.space.detach(cursor);
    })
}

#[test]
fn an_unmap_on_another_cpu_waits_for_a_call_that_wrote_the_memory_without_the_lock() {
    // The runner's form of #2339: the call's copy is over before the
    // unmap returns (and the range can be given out again).
    let mut cpu = Cpu::new(true, true, "Clock");
    let first = cpu.run();
    let unmapped = Arc::new(AtomicBool::new(false));
    let (process, flags, done) = (cpu.process.clone(), cpu.state.borrow().flags.clone(), unmapped.clone());
    let other = Arc::new(Mutex::new(None));
    let started = other.clone();
    *cpu.seen.during.lock().unwrap() = Some(Box::new(move |memory: &mut dyn Memory| {
        // In the middle of the call, its memory in use: another thread
        // unmaps it. Its barrier asks this CPU to stop, and waits.
        assert_eq!(memory.read(OUT64, 8), Some(STAMP.to_le_bytes().to_vec()));
        *started.lock().unwrap() = Some(unmap_on_another_cpu(process, OUT64, done.clone()));
        until(|| flags.stop.load(Ordering::SeqCst));
        assert!(!done.load(Ordering::SeqCst), "the unmap returned while the call was using the memory");
        // (The unmap is applied to this CPU before it next touches the
        // memory: nothing is written to a page that is gone.)
        assert_eq!(memory.write(OUT64, &[0x11; 8]), None, "the page went first: not written");
        None
    }));
    // The call, refused, is made with the lock, which finds no page;
    // the program goes on with its answer.
    cpu.uc.mem_write(KEPT, &[0xEE; 24]).unwrap();
    {
        let mut memory = UnicornGuestMemory { uc: &mut cpu.uc, run: Some(&cpu.state) };
        memory.call_guest_full(CODE, &[], None, None).expect("the program returned");
    }
    let kept = cpu.uc.mem_read_as_vec(KEPT, 24).unwrap();
    other.lock().unwrap().take().unwrap().join().unwrap();
    assert!(unmapped.load(Ordering::SeqCst));
    assert_eq!(cpu.state.borrow().error, None);
    assert_eq!(cpu.counts(), (2, 0, 1));
    assert_eq!(kept[..8], 0u64.to_le_bytes(), "the call with the lock could not write");
    assert_eq!(kept[8..16], first.0[8..16], "the stack as after every call");
    assert!(cpu.uc.mem_read_as_vec(OUT64, 8).is_err(), "unmapped on this CPU too");
}

#[test]
fn a_call_that_wrote_before_another_cpus_unmap_is_over_before_the_unmap_returns() {
    let mut cpu = Cpu::new(true, true, "Clock");
    let first = cpu.run();
    let unmapped = Arc::new(AtomicBool::new(false));
    let (process, flags, done) = (cpu.process.clone(), cpu.state.borrow().flags.clone(), unmapped.clone());
    let other = Arc::new(Mutex::new(None));
    let started = other.clone();
    *cpu.seen.during.lock().unwrap() = Some(Box::new(move |memory: &mut dyn Memory| {
        // The call has written; then another thread unmaps the page.
        // While the call goes on, the unmap does not return.
        assert_eq!(memory.write(OUT64, &[0x11; 8]), Some(()));
        *started.lock().unwrap() = Some(unmap_on_another_cpu(process, OUT64, done.clone()));
        until(|| flags.stop.load(Ordering::SeqCst));
        assert!(!done.load(Ordering::SeqCst), "the unmap returned while the call was using the memory");
        Some(Answer { value: 1, wide: false })
    }));
    cpu.uc.mem_write(KEPT, &[0xEE; 24]).unwrap();
    {
        let mut memory = UnicornGuestMemory { uc: &mut cpu.uc, run: Some(&cpu.state) };
        memory.call_guest_full(CODE, &[], None, None).expect("the program returned");
    }
    other.lock().unwrap().take().unwrap().join().unwrap();
    assert!(unmapped.load(Ordering::SeqCst), "it returned once the call was over and this CPU had applied it");
    assert_eq!(cpu.state.borrow().error, None);
    assert_eq!(cpu.counts(), (1, 1, 0), "answered without the lock");
    let kept = cpu.uc.mem_read_as_vec(KEPT, 24).unwrap();
    assert_eq!(kept[..16], first.0[..16], "the program went on where the call returns, with its answer");
    assert!(cpu.uc.mem_read_as_vec(OUT64, 8).is_err(), "unmapped on this CPU too");
}
