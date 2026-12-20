//! Architecture-independent bare-metal Win32 process runner.
//!
//! Programs run natively in user mode in an address space of their own;
//! their imports are thunks that trap into OTW's Win32 subsystem
//! (`otw_vm::win32`), which reaches the program's memory and calls back
//! into it through `NativeMemory`. CPU-specific register layout, thunk
//! encoding, thread-block setup, callback framing, and fault decoding live
//! behind [`ArchProcess`] (`crate::process::Arch`).

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use otw_vm::kernel::eh;
use otw_vm::kernel::iat::{IatEntry, THUNK_BASE, THUNK_STRIDE};
use otw_vm::kernel::image::{Image, EXCEPTION_DISPATCHER, KERNEL_DLL, THREAD_RETURN};
use otw_vm::kernel::layout::{self, SENTINEL_BASE, STACK_BASE, STACK_SIZE, STACK_TOP, TIB_BASE};
use otw_vm::kernel::memory::{self, ApiOutcome, FullRegisters, GuestMemory, Registers, Resume, ThreadRun};
use otw_vm::kernel::pe::{ImportName, PeImage};
use otw_vm::kernel::syscall::{Args, SystemCalls};
use otw_vm::vm::Vm;
use otw_vm::win32::{kobj, SharedState};

use crate::paging::AddressSpace;
use crate::process::Arch;
use crate::user::UserRegs;
use crate::{apic, log};

pub(crate) const PAGE: u64 = 4096;
/// A 64-bit program's first thread gets nearly 2 MiB of stack.
const X64_STACK_LOW: u64 = 0x0001_0000;
const TEB64_SIZE: u64 = 0x3000;
const TIB_SIZE: u64 = 0x1000;
/// Where callbacks return.
pub(crate) const CALLBACK_RETURN: u64 = SENTINEL_BASE as u64;
/// Callbacks within callbacks, at most.
const MAX_DEPTH: usize = 48;

/// What a synchronous user-mode exit asks [`Runner::execute`] to do next
/// (once the process lock is held again).
pub(crate) enum UserStep {
    /// Handled in-place (demand-paged fault-in, copy-on-write, DEP execute
    /// grant, UMIP emulation, direct NTDLL service routing, or SEH frame
    /// delivery); resume user mode.
    Resume,
    /// The program called the import thunk at `thunk`.
    SystemCall { thunk: u64 },
    /// A guest callback returned (`CALLBACK_RETURN`), producing `value`.
    CallbackReturn(u64),
    /// The process ended (`runner.end(...)` was called).
    Ended,
}

/// Architecture-specific user-mode ABI, thunks, thread block, callback
/// framing, and fault handling for [`Runner`].
pub(crate) trait ArchProcess {
    const IS_ARM64: bool;

    fn supports_image(image: &PeImage) -> Result<(), &'static str>;
    fn write_thunks_and_sentinel(runner: &Runner);
    fn init_peb64(runner: &Runner, peb: u64);

    fn set_thread_block(root: u64, x64: bool, tib: u64);
    fn clear_thread_block();

    fn init_thread_regs(
        runner: &Runner,
        x64: bool,
        tib: u64,
        top: u64,
        entry: u64,
        param: Option<u64>,
        return_thunk: u64,
    ) -> UserRegs;
    fn dll_init_caller(x64: bool, tib: u64, sp: u64) -> UserRegs;

    /// Enter user mode without the process lock, handling timer yields and
    /// lockless fast-path calls. Returns `true` when user mode stopped only
    /// due to timer/wake preemption.
    fn step_unlocked(runner: &Runner, regs: &mut UserRegs) -> bool;

    /// Handle a synchronous user-mode exit with the process lock held.
    fn step_sync(runner: &Runner, regs: &mut UserRegs) -> UserStep;
    fn exit_doing(regs: &UserRegs) -> &'static &'static str;

    fn stack_pointer(regs: &UserRegs) -> u64;
    fn set_pc(regs: &mut UserRegs, pc: u64);
    fn return_value(regs: &UserRegs) -> u64;
    fn read_return_address(runner: &Runner, regs: &UserRegs, x64: bool) -> Option<u64>;
    fn read_arg(runner: &Runner, regs: &UserRegs, x64: bool, index: usize) -> Option<u64>;
    fn complete_call(regs: &mut UserRegs, x64: bool, return_address: u64, outcome: &ApiOutcome);

    fn setup_callback(
        runner: &Runner,
        caller: &UserRegs,
        function: u64,
        args: &[u64],
        ebp: Option<u64>,
        ecx: Option<u64>,
    ) -> Box<UserRegs>;
    fn longjmp_resume(regs: &UserRegs) -> Resume;

    fn xmm(regs: &UserRegs, index: usize) -> u64;
    fn set_xmm0(regs: &mut UserRegs, bits: u64);
    /// A call's arguments with floating-point ones among them
    /// (`GuestMemory::call_guest_float`): the ones `setup_callback` places,
    /// and the vector register each float goes in besides.
    fn float_args(args: &[u64], floats: &[bool], x64: bool) -> (Vec<u64>, Vec<(usize, u64)>);
    /// Vector register `index`'s low 64 bits set to `bits` (the rest 0).
    fn set_vector(regs: &mut UserRegs, index: usize, bits: u64);
    /// Where a call's floating-point result is, as a double's bits (or a
    /// float's in the low 32): XMM0 (D0); a 32-bit x86 call's, ST0
    /// rounded to a double (the callee pushed it on the x87 stack; the
    /// caller's registers, its x87 stack among them, are put back after).
    fn float_result(regs: &UserRegs, x64: bool) -> u64;
    fn to_registers(regs: &UserRegs) -> Registers;
    fn to_full_registers(regs: &UserRegs) -> FullRegisters;
    fn from_full_registers(regs: &mut UserRegs, full: &FullRegisters, teb: u64, with_pc: bool);
    fn resume_from_full(full: &FullRegisters) -> Resume;
    fn apply_resume(regs: &mut UserRegs, teb: u64, resume: Resume, full: Option<FullRegisters>);
}

/// The programs running (for the status report): their runners.
static RUNNERS: otw_vm::platform::sync::Mutex<Vec<usize>> = otw_vm::platform::sync::Mutex::new(Vec::new());

/// Log what each running program is doing (every ten seconds, from the
/// desktop; with OTW_TRACE_STATUS=1): calls by name since the last report,
/// each thread's last calls, and the latest.
pub fn report() {
    if otw_vm::platform::env::var("OTW_TRACE_STATUS").map_or(true, |v| v == "0") {
        return;
    }
    // (The list stays locked: a program that ends leaves it first, and
    // its Runner goes only after.)
    // The lines are written once the program's lock is given back (the
    // serial port is slow: its threads would wait for the lock meanwhile).
    let mut lines: Vec<String> = Vec::new();
    let runners = RUNNERS.lock().unwrap();
    for &runner in runners.iter() {
        let runner = unsafe { &*(runner as *const Runner) };
        // A lock held for good would hold the reports up for good: try
        // for a while, then say who holds it.
        let mut hold = None;
        for _ in 0..200 {
            if runner.lock.abandoned() {
                break;
            }
            hold = otw_vm::kernel::lock::Hold::try_urgent(&runner.lock);
            if hold.is_some() {
                break;
            }
            crate::sched::sleep_us(1000);
        }
        let Some(_hold) = hold else {
            if !runner.lock.abandoned() {
                lines.push(alloc::format!("OTW kernel: [threads] {}: its lock is {}", runner.name, runner.lock.holder_said()));
                if let Some(holder) = runner.lock.holder() {
                    lines.push(describe_task(holder.as_u64()));
                }
            }
            continue;
        };
        let mut recent = runner.recent_calls(6);
        recent.reverse();
        let mut counts: Vec<(String, u64)> = core::mem::take(&mut *runner.counts.borrow_mut()).into_iter().collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        let top: Vec<String> = counts.iter().map(|(n, c)| alloc::format!("{n} {c}")).collect();
        lines.push(alloc::format!("OTW kernel: [calls] {}", top.join(", ")));
        let mut times: Vec<(String, (u64, u64, u64))> = core::mem::take(&mut *runner.times.borrow_mut()).into_iter().collect();
        times.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
        let times: Vec<String> = times.iter().take(25).map(|(n, (c, total, max))| alloc::format!("{n} {}ms/{c} (max {}ms)", total / 1000, max / 1000)).collect();
        lines.push(alloc::format!("OTW kernel: [time] {}", times.join(", ")));
        let now = crate::apic::now_us();
        let threads: Vec<String> = runner
            .last_call
            .0
            .borrow()
            .iter()
            .filter(|(_, (names, _, _))| names.back().is_some_and(|n| n != "ThreadReturn"))
            .map(|(task, (names, at, calls))| {
                let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
                alloc::format!("{task}:{}@{}ms/{calls}", names.join(">"), (now - at) / 1000)
            })
            .collect();
        lines.push(alloc::format!("OTW kernel: [threads] {}", threads.join(" ")));
        // The stacks of threads blocked for a while: the return
        // addresses in program modules (module+offset) from their stack
        // pointer up.
        let modules: Vec<(String, u64, u64)> =
            runner.modules.borrow().iter().map(|m| (m.name.clone(), m.image_base as u64, m.size as u64)).collect();
        for (task, (_, at, _)) in runner.last_call.0.borrow().iter() {
            if now - at < 3_000_000 && otw_vm::platform::env::var_os("OTW_TRACE_STACKS").is_none() {
                continue;
            }
            let Some(&rsp) = runner.last_rsp.0.borrow().get(task) else { continue };
            let mut found: Vec<String> = Vec::new();
            let mut address = rsp & !7;
            while found.len() < 24 && address < rsp + 0x3000 {
                let mut word = [0u8; 8];
                if !runner.space.is_mapped(address & !(PAGE - 1)) || !runner.space.read(address, &mut word) {
                    break;
                }
                let value = u64::from_le_bytes(word);
                if let Some((name, base, _)) = modules.iter().find(|(_, base, size)| value > *base && value < base + size) {
                    found.push(alloc::format!("{name}+{:#x}", value - base));
                }
                address += 8;
            }
            lines.push(alloc::format!("OTW kernel: [stack] {task}: {}", found.join(" ")));
        }
        lines.push(alloc::format!(
            "OTW kernel: [status] {} calls, {} threads on CPUs; last: {}",
            runner.api_calls.get(),
            runner.workers.borrow().len(),
            recent.join(", ")
        ));
    }
    drop(runners);
    for line in lines {
        log!("{line}");
        crate::sched::yield_now();
    }
}

/// What task `id` (a lock's holder) is doing, for the status report
/// (#472).
fn describe_task(id: u64) -> String {
    let Some(d) = crate::sched::describe(id) else {
        return alloc::format!("OTW kernel: [threads]   task {id} is not running, ready or asleep (ended or given up)");
    };
    let call = if d.call == 0 { String::from("none") } else { otw_vm::kernel::iat::call_name(unsafe { &*(d.call as *const IatEntry) }) };
    let tag = crate::profile::name(d.tag);
    let stack: Vec<String> = d.stack.iter().map(|o| alloc::format!("{o:#x}")).collect();
    alloc::format!(
        "OTW kernel: [threads]   task {id} is {}, process {:#x}, in {call}, doing {tag:?}, {} kernel locks; kernel stack: {}",
        d.place,
        d.pid,
        d.locks,
        stack.join(" ")
    )
}

/// Where the CPUs' time went since the last report (OTW_PROFILE): idle,
/// program code by module and place, kernel work by call or task.
pub fn profile_report() {
    if !crate::profile::on() {
        return;
    }
    let (calls, contended) = crate::heap::take_counts();
    log!("OTW kernel: [profile] heap: {} blocks on the ordered free list; {calls} allocations and frees, {contended} found the heap's lock taken", crate::heap_blocks());
    // Who allocates: the sampled allocations by kernel work, and the
    // sizes each one asks for most.
    let (sites, lost) = crate::heap::take_sites();
    let every = crate::heap::SAMPLE_EVERY;
    let mut by_tag: BTreeMap<usize, (u64, Vec<(usize, u64)>)> = BTreeMap::new();
    for &(tag, class, n) in &sites {
        let entry = by_tag.entry(tag).or_default();
        entry.0 += n;
        entry.1.push((class, n));
    }
    let total: u64 = sites.iter().map(|s| s.2).sum();
    let mut tags: Vec<(usize, (u64, Vec<(usize, u64)>))> = by_tag.into_iter().collect();
    tags.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    let top: Vec<String> = tags
        .iter()
        .take(20)
        .map(|(tag, (n, sizes))| {
            let what = if *tag == 0 { "untagged" } else { crate::profile::name(*tag) };
            // `sites` came the most first: so do the sizes.
            let sizes: Vec<String> = sizes.iter().take(3).map(|(class, k)| alloc::format!("<={class} B {}%", k * 100 / n.max(&1))).collect();
            alloc::format!("{what} ~{} ({})", n * every, sizes.join(" "))
        })
        .collect();
    if total > 0 {
        log!("OTW kernel: [profile] heap allocations by work (~{} counted one in {every}, {lost} lost): {}", total * every, top.join(", "));
    }
    let samples = crate::profile::take();
    if samples.is_empty() {
        return;
    }
    let counts: Vec<u64> = otw_vm::win32::kobj::COUNTS.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
    log!(
        "OTW kernel: [profile] waits: {} notifications woke {} threads, {} woken by key, {} parks ({} woken)",
        counts[0], counts[1], counts[2], counts[3], counts[4]
    );
    for (what, counts) in [
        ("pipe data", &otw_vm::win32::kobj::PIPE_WAITS),
        ("completion packets", &otw_vm::win32::kobj::PORT_WAITS),
        ("process locks", &otw_vm::kernel::lock::LOCK_WAITS),
    ] {
        let c: Vec<u64> = counts.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
        if c[0] > 0 {
            log!(
                "OTW kernel: [profile] {what}: {} taken, waited {} us on average, {} us at most; over 1 ms {}, over 5 ms {}, over 20 ms {}",
                c[0], c[1] / c[0], c[2], c[3], c[4], c[5]
            );
        }
    }
    {
        let n: Vec<u64> = LOCKLESS.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
        let w: Vec<u64> = LOCKLESS_WAKES.iter().map(|c| c.swap(0, core::sync::atomic::Ordering::Relaxed)).collect();
        if n[1..].iter().any(|&c| c > 0) {
            log!(
                "OTW kernel: [profile] calls without the lock: {} answered ({} WakeByAddress with nobody waiting); went the usual way: {} no entry, {} no TEB, {} off the stack, {} refused or someone to wake ({} WakeByAddress)",
                n[5], w[0], n[1], n[2], n[3], n[4], w[1]
            );
        }
    }
    // Each busy program's lock: how much of the time it was held (a lock
    // held nearly all the time makes threads wait however it is handed
    // over), and how its waiters fared.
    {
        static LAST: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
        let now = apic::now_us();
        let span = now.saturating_sub(LAST.swap(now, core::sync::atomic::Ordering::Relaxed)).max(1);
        let runners = RUNNERS.lock().unwrap();
        for &runner in runners.iter() {
            let runner = unsafe { &*(runner as *const Runner) };
            let holds = runner.lock.take_holds();
            let s = runner.lock.take_stats();
            if s.taken < 1000 {
                continue;
            }
            let top: Vec<String> = holds.iter().take(16).map(|(what, n, us)| alloc::format!("{what} {n}x {} ms", us / 1000)).collect();
            log!("OTW kernel: [profile] lock of {} (space {:#x}) held for: {}", runner.name, runner.space.root, top.join(", "));
            log!(
                "OTW kernel: [profile] lock of {} (space {:#x}): taken {}, held {}% of the time ({} us a hold); {} waited, {} us on average; {} slept, {} woken and beaten to it",
                runner.name,
                runner.space.root,
                s.taken,
                s.held_us * 100 / span,
                s.held_us / s.taken,
                s.contended,
                s.waited_us / s.contended.max(1),
                s.slept,
                s.beaten
            );
        }
    }
    // Each program's address space and modules: their names and places
    // only, under its lock (copying every export, tens of thousands of
    // names for xul.dll, held Firefox's lock a second per report: #91).
    let mut spaces: Vec<(u64, String, Vec<(String, u64, u64)>)> = Vec::new();
    {
        let runners = RUNNERS.lock().unwrap();
        for &runner in runners.iter() {
            let runner = unsafe { &*(runner as *const Runner) };
            // (Not for good: a program that keeps its lock is left out, #563.)
            let Some(_hold) = otw_vm::kernel::lock::Hold::look_within(&runner.lock, core::time::Duration::from_millis(200)).got() else { continue };
            let modules = runner.modules.borrow().iter().map(|m| (m.name.clone(), m.image_base as u64, m.size as u64)).collect();
            spaces.push((runner.space.root, runner.name.clone(), modules));
        }
    }
    // Where program code was sampled: (space, module) to its offsets.
    let mut sampled: BTreeMap<(usize, usize), Vec<u32>> = BTreeMap::new();
    let module_of = |space: u64, at: u64| -> Option<(usize, usize)> {
        let index = spaces.iter().position(|(root, _, _)| *root == space)?;
        let module = spaces[index].2.iter().position(|(_, base, size)| at >= *base && at < base + size)?;
        Some((index, module))
    };
    for s in samples.iter().filter(|s| s.kind == crate::profile::USER) {
        if let Some((space, module)) = module_of(s.space, s.at) {
            sampled.entry((space, module)).or_default().push((s.at - spaces[space].2[module].1) as u32);
        }
    }
    // The exports nearest those offsets: one pass over each sampled
    // module's exports, under its program's lock again (if it still runs,
    // with the module where it was).
    let mut names: BTreeMap<(usize, usize, u32), (u32, String)> = BTreeMap::new();
    {
        let runners = RUNNERS.lock().unwrap();
        for (&(space, module), rvas) in &sampled {
            let Some(runner) = runners.iter().map(|&r| unsafe { &*(r as *const Runner) }).find(|r| r.space.root == spaces[space].0) else { continue };
            let Some(_hold) = otw_vm::kernel::lock::Hold::look_within(&runner.lock, core::time::Duration::from_millis(200)).got() else { continue };
            let (name, base, _) = &spaces[space].2[module];
            let modules = runner.modules.borrow();
            let Some(loaded) = modules.iter().find(|m| m.image_base as u64 == *base && &m.name == name) else { continue };
            let image_base = loaded.image_base;
            let exports = loaded.exports_by_name.iter().map(|(name, &va)| (va.wrapping_sub(image_base), name.as_str()));
            for (rva, near) in rvas.iter().zip(otw_vm::kernel::symbols::nearest(exports, rvas)) {
                if let Some(near) = near {
                    names.insert((space, module, *rva), near);
                }
            }
        }
    }
    // Summed by what they were, as numbers (cheap), and named once per
    // place; stepping aside now and then for the desktop (`report`: a
    // format! per sample, in the desktop's loop, held its input up: #105).
    let total = samples.len() as u64;
    let mut idle = 0u64;
    let mut user = 0u64;
    // Program code: (module, offset in it), or (none, address).
    let mut program: BTreeMap<(Option<(usize, usize)>, u64), u64> = BTreeMap::new();
    // Kernel work: (tag, 0), or (0, task) when not tagged.
    let mut work: BTreeMap<(usize, u64), u64> = BTreeMap::new();
    // Kernel code outside tagged work: (task, address).
    let mut code: BTreeMap<(u64, u64), u64> = BTreeMap::new();
    let mut steps = crate::report::Steps::new();
    for s in &samples {
        steps.step();
        match s.kind {
            crate::profile::IDLE => idle += 1,
            crate::profile::USER => {
                user += 1;
                let key = match module_of(s.space, s.at) {
                    Some((space, module)) => (Some((space, module)), s.at - spaces[space].2[module].1),
                    None => (None, s.at & !0xFF),
                };
                *program.entry(key).or_default() += 1;
            }
            crate::profile::KERNEL_CODE => *code.entry((s.task, s.at & !0xF)).or_default() += 1,
            _ => {
                let key = if crate::profile::name(s.at as usize).is_empty() { (0, s.task) } else { (s.at as usize, 0) };
                *work.entry(key).or_default() += 1;
            }
        }
    }
    let mut kernel: BTreeMap<String, u64> = BTreeMap::new();
    let mut by_module: BTreeMap<String, u64> = BTreeMap::new();
    let mut places: BTreeMap<String, u64> = BTreeMap::new();
    let mut kernel_code: BTreeMap<String, u64> = BTreeMap::new();
    for ((module, at), count) in program {
        steps.step();
        let (module_name, place) = match module {
            Some((space, module)) => {
                let name = &spaces[space].2[module].0;
                let rva = at as u32;
                let place = match names.get(&(space, module, rva)) {
                    Some((e, n)) if rva - e < 0x1000 => alloc::format!("{name}!{n}+{:#x}", rva - e),
                    _ => alloc::format!("{name}+{:#x}", rva & !0xFF),
                };
                (name.clone(), place)
            }
            None => (String::from("?"), alloc::format!("{at:#x}")),
        };
        *by_module.entry(module_name).or_default() += count;
        *places.entry(place).or_default() += count;
    }
    for ((tag, task), count) in work {
        let key = if tag == 0 { alloc::format!("[task {task}]") } else { String::from(crate::profile::name(tag)) };
        *kernel.entry(key).or_default() += count;
    }
    for ((task, at), count) in code {
        *kernel.entry(alloc::format!("[task {task}]")).or_default() += count;
        // (With OTW_PROFILE_RIPS, by place only: see them with the linker's map.)
        let key = if option_env!("OTW_PROFILE_RIPS").is_some() { alloc::format!("{at:#x}") } else { alloc::format!("{task}@{at:#x}") };
        *kernel_code.entry(key).or_default() += count;
    }
    let top = |map: BTreeMap<String, u64>, n: usize| -> String {
        let mut v: Vec<(String, u64)> = map.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v.iter().take(n).map(|(k, c)| alloc::format!("{k} {:.1}%", *c as f64 * 100.0 / total as f64)).collect::<Vec<_>>().join(", ")
    };
    let kernel_total = total - idle - user;
    let lines = [
        alloc::format!(
            "OTW kernel: [profile] {} samples: idle {:.1}%, programs {:.1}%, kernel {:.1}%",
            total,
            idle as f64 * 100.0 / total as f64,
            user as f64 * 100.0 / total as f64,
            kernel_total as f64 * 100.0 / total as f64
        ),
        alloc::format!("OTW kernel: [profile] kernel: {}", top(kernel, 25)),
        alloc::format!("OTW kernel: [profile] kernel code (image offsets): {}", top(kernel_code, if option_env!("OTW_PROFILE_RIPS").is_some() { 400 } else { 80 })),
        alloc::format!("OTW kernel: [profile] modules: {}", top(by_module, 12)),
        alloc::format!("OTW kernel: [profile] places: {}", top(places, 25)),
    ];
    for line in lines {
        crate::sched::yield_now();
        log!("{line}");
    }
}

/// How a program run ended.
pub enum Ended {
    Exited(u32),
    /// An exception nobody handled ended it: shown already ("has stopped
    /// working", #28).
    Crashed(u32),
    /// Another process (Task Manager, TerminateProcess) ended it.
    Terminated(u32),
    Failed(String),
    /// It cannot run: a DLL it needs is missing, or lacks a function it
    /// calls. Windows says so (a message box) and the process ends with
    /// the status for it.
    Missing(otw_vm::win32::dlls::Missing),
}

/// Why a run of program code stopped.
enum Stop {
    /// The process ended (or failed).
    Ended,
    /// A callback returned (`int 0x81`), or was left to unwind to an outer
    /// level (exception handling).
    Returned(u64),
    /// The thread waits (its call is made again when it runs next).
    Suspended,
    /// The thread ended.
    ThreadExited(u32),
}

/// What a thread asked for in its last system call.
#[derive(Clone, Copy)]
enum Signal {
    Suspend,
    Exit(u32),
}

/// A thread that is not running.
struct Thread {
    id: u32,
    regs: Box<UserRegs>,
    tib: u64,
    levels: Vec<u64>,
}

/// State each thread of a program has (kept by the task running it).
struct PerTask<T: Default>(RefCell<alloc::collections::BTreeMap<u64, T>>);

impl<T: Default> PerTask<T> {
    fn new() -> Self {
        Self(RefCell::new(alloc::collections::BTreeMap::new()))
    }

    fn borrow_mut(&self) -> core::cell::RefMut<'_, T> {
        let id = crate::sched::current_id();
        core::cell::RefMut::map(self.0.borrow_mut(), |m| m.entry(id).or_default())
    }

    fn borrow(&self) -> core::cell::Ref<'_, T> {
        let id = crate::sched::current_id();
        self.0.borrow_mut().entry(id).or_default();
        core::cell::Ref::map(self.0.borrow(), |m| &m[&id])
    }

    fn take(&self) -> T {
        core::mem::take(&mut *self.borrow_mut())
    }

    fn set(&self, value: T) {
        *self.borrow_mut() = value;
    }

    fn forget(&self) {
        self.0.borrow_mut().remove(&crate::sched::current_id());
    }
}

/// The program's memory, threads and state.
pub(crate) struct Runner {
    pub(crate) space: AddressSpace,
    /// The process's subsystem state (checked: never borrowed while its
    /// code runs, when other threads may want it).
    state: Rc<RefCell<SharedState>>,
    pub(crate) x64: bool,
    /// A 32-bit process whose image is large address aware: 4 GiB, as
    /// under WOW64 (#250).
    pub(crate) large_address_aware: bool,
    pub(crate) entries: Vec<IatEntry>,
    /// For each entry, whether it is a call answered without the lock
    /// (`win32::lockless::code`), as the import resolves (a thunk that
    /// `GetProcAddress` handed out names its function only then): set
    /// under the lock by the entry's first call, read without it.
    lockless: Vec<core::sync::atomic::AtomicU8>,
    /// The threads waiting for a wake-up on an address (what a wake-up
    /// made without the lock looks at: `win32::lockless::AddressWaiters`).
    address_waiters: alloc::sync::Arc<otw_vm::win32::lockless::AddressWaiters>,
    /// The process's count of vectored exception handlers, that
    /// OutputDebugString without the lock looks at (#263).
    vectored_handlers: alloc::sync::Arc<otw_vm::win32::lockless::VectoredHandlers>,
    /// The process's heap, with its own lock: the C runtime's `malloc` and
    /// `free` made without the process's lock use it (#203).
    heap: otw_vm::win32::GuestHeap,
    /// The program's file name.
    name: String,
    /// Each entry's profile tag (OTW_PROFILE), made when first called.
    tags: RefCell<Vec<usize>>,
    pub(crate) syscalls: Rc<dyn SystemCalls>,
    /// The loaded modules (to name code addresses when a program fails).
    modules: Rc<RefCell<Vec<otw_vm::win32::LoadedModule>>>,
    pub(crate) dispatcher: u64,
    thread_return: u64,
    /// Address ranges the program may use; their pages are made when first
    /// touched.
    reserved: RefCell<Vec<(u64, u64)>>,
    ended: RefCell<Option<Ended>>,
    /// Whether `ended` is set (looked at without the lock).
    ended_flag: core::sync::atomic::AtomicBool,
    /// The exit code `ended` gives (looked at without the lock, #572).
    exit: core::sync::atomic::AtomicU32,
    /// A thread called ExitProcess (or TerminateProcess on the process
    /// itself) and waits for the lock to do it (#583): the watch over
    /// ending processes looks at it as at one exiting, with `exit` the
    /// code it asked for.
    exit_asked: core::sync::atomic::AtomicBool,
    /// The process's id (looked at without the lock, #572).
    pid: u32,
    api_calls: Cell<u64>,
    /// Collect the calls for the status report (OTW_TRACE_STATUS).
    trace_status: bool,
    /// OTW_TEST_NO_MEMORY: the imports (by name, `;` between) whose calls
    /// ask the heap for a block it cannot give (#349).
    no_memory: Option<String>,
    /// OTW_TEST_SPIN: the imports whose calls loop for good in OTW's code
    /// without ever waiting or looking whether the process ends (#572).
    spin_in: Option<String>,
    /// OTW_TEST_PANIC: the imports whose calls panic in the middle of the
    /// call, as a bug in their code would (#365).
    panic_in: Option<String>,
    /// Its threads not stopped yet (#364: the memory of a process given
    /// up goes once none is left).
    threads: otw_vm::kernel::contain::Threads,
    /// Each thread's last call, when it was made, and its calls so far.
    last_call: PerTask<(alloc::collections::VecDeque<String>, u64, u64)>,
    /// Each thread's stack pointer at its last call (OTW_TRACE_STATUS:
    /// the status report shows the stacks of threads blocked long).
    last_rsp: PerTask<u64>,
    /// Calls by name since the last status report.
    counts: RefCell<alloc::collections::BTreeMap<String, u64>>,
    /// Calls by name since the last status report: how many, the time
    /// they took in all and at most (microseconds).
    times: RefCell<alloc::collections::BTreeMap<String, (u64, u64, u64)>>,
    /// Exception handling's request to continue elsewhere.
    resume: PerTask<Option<Resume>>,
    resume_full: PerTask<Option<FullRegisters>>,
    /// The stack pointers below which each running callback's frames lie
    /// (outermost first).
    levels: PerTask<Vec<u64>>,
    /// The running threads (id, TIB), outermost first: a thread runs the
    /// others from inside its waits.
    running: RefCell<Vec<(u32, u64)>>,
    waiting: RefCell<Vec<Thread>>,
    /// How many threads it made (the first is 1).
    next_thread: Cell<u32>,
    /// The first thread's id: thread ids are system-wide, given out by the
    /// subsystem (`SystemCalls::first_thread_id`, #86).
    first_thread: Cell<u32>,
    signal: PerTask<Option<Signal>>,
    /// The subsystem's lock: one thread at a time in the subsystem; program
    /// code runs without it.
    lock: alloc::sync::Arc<otw_vm::kernel::lock::BigLock>,
    /// Threads get tasks of their own (and so other CPUs).
    parallel: bool,
    /// The threads running as tasks of their own: task id → (thread id,
    /// thread block).
    workers: RefCell<alloc::collections::BTreeMap<u64, (u32, u64)>>,
    /// The threads in a call into the subsystem (with its lock, or waiting
    /// in it with the lock given up), and their registers there (#508:
    /// a crash dump's other threads; read only with the lock, which a
    /// thread needs back before its call returns).
    in_call: RefCell<Vec<(u32, *const UserRegs)>>,
    /// Each module's TLS template, copied for every thread.
    tls: RefCell<Vec<Vec<u8>>>,
    /// Memory shared between mappings (sections, and 64-bit memory above
    /// 4 GiB with its low alias), by address: size, alias, the memory.
    shared: RefCell<alloc::collections::BTreeMap<u64, (u64, Option<u64>, alloc::sync::Arc<memory::SharedMemory>)>>,
    /// Pages mapped copy-on-write (DLL images, read-only views of files,
    /// which other processes map too), by address: kept while mapped.
    shared_pages: RefCell<alloc::collections::BTreeMap<u64, alloc::sync::Arc<memory::SharedPages>>>,
    /// The code the kernel put in the program's memory (import thunks and
    /// the machine code bound to imports): [start, end).
    pub(crate) code: Cell<(u64, u64)>,
    /// Threads' stacks and thread blocks: data, never code.
    data: RefCell<Vec<(u64, u64)>>,
    /// Each thread's stack, thread block and TLS block (as reserved), to
    /// give back when it ends (#220).
    thread_ranges: RefCell<alloc::collections::BTreeMap<u32, Vec<(u64, u64)>>>,
    /// The last ranges unmapped (for when a program touches one).
    unmapped: RefCell<alloc::collections::VecDeque<(u64, u64)>>,
    /// The last calls made (for when a program ends badly).
    /// (Entries, by index: named only when shown.)
    recent: RefCell<alloc::collections::VecDeque<usize>>,
    /// The program as loaded (its modules' bytes, its imports, its own
    /// handle to the state): the runner's, so that dropping the runner
    /// frees all of it (#370). Last: dropped after everything above, as
    /// when it was the caller's.
    vm: Vm,
}

/// How a call that may go without the process's lock went (OTW_PROFILE).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lockless {
    /// Not one such call: the usual way.
    NotHandled,
    /// Its thunk is not where its index says.
    NoEntry,
    /// The thread's TEB could not be read.
    NoTeb,
    /// The return address is not on the thread's stack (as its TEB says).
    OffStack,
    /// The call itself could not (memory off the stack, a bad date, a
    /// thread to wake).
    Refused,
    Answered,
}

/// Each [`Lockless`] outcome's count since the last profile report.
static LOCKLESS: [core::sync::atomic::AtomicU64; 6] = [const { core::sync::atomic::AtomicU64::new(0) }; 6];
/// Of those, `WakeByAddressSingle`/`All`: answered without the lock (no
/// thread waiting on the address's bucket), and gone the usual way
/// (someone to wake), for the profiler.
static LOCKLESS_WAKES: [core::sync::atomic::AtomicU64; 2] = [const { core::sync::atomic::AtomicU64::new(0) }; 2];

/// A thread's own stack, [low, high), as a call made without the process's
/// lock may use it (`Runner::lockless_call`): pages mapped (and, to write,
/// writable) already; nothing else.
struct StackMemory<'a> {
    space: &'a AddressSpace,
    low: u64,
    high: u64,
}

impl StackMemory<'_> {
    fn within(&self, va: u64, len: usize) -> bool {
        va >= self.low && va.checked_add(len as u64).is_some_and(|end| end <= self.high)
    }
}

impl otw_vm::win32::lockless::Memory for StackMemory<'_> {
    fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        if !self.within(va, len) {
            return None;
        }
        self.read_present(va, len)
    }

    fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        if !self.within(va, bytes.len()) {
            return None;
        }
        self.write_present(va, bytes)
    }

    fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        // The page tables only (a page not brought in yet, which `touch`
        // would bring in with the runner's state, is not read), and only
        // once they are all there (#336).
        if !memory::range_usable(va, len, crate::protection::USER_END, |page| self.space.is_mapped(page)) {
            return None;
        }
        let mut bytes = vec![0u8; len];
        self.space.read(va, &mut bytes).then_some(bytes)
    }

    fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        // Every page writable first: nothing is written unless all is.
        let mut page = va & !(PAGE - 1);
        while page < va + bytes.len() as u64 {
            self.space.translate_writable(page)?;
            page += PAGE;
        }
        let mut done = 0;
        while done < bytes.len() {
            let at = va + done as u64;
            let pointer = self.space.translate_writable(at)?;
            let n = (bytes.len() - done).min(4096 - (at & 0xFFF) as usize);
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), pointer, n) };
            done += n;
        }
        Some(())
    }
}

/// What the subsystem sees of the program (`GuestMemory`), while it runs a
/// system call made with `regs`.
struct NativeMemory<'a> {
    runner: &'a Runner,
    regs: *mut UserRegs,
}

impl Runner {
    pub(crate) fn reserve(&self, start: u64, size: u64) {
        let start = start & !(PAGE - 1);
        let end = (start + size + PAGE - 1) & !(PAGE - 1);
        self.reserved.borrow_mut().push((start, end));
    }

    pub(crate) fn reserved_at(&self, address: u64) -> bool {
        self.reserved.borrow().iter().any(|&(s, e)| address >= s && address < e)
    }

    /// Make the page at `address` if the program may use it.
    pub(crate) fn fault_in(&self, address: u64) -> bool {
        self.reserved_at(address) && !self.space.is_mapped(address) && self.space.map(address & !(PAGE - 1), PAGE)
    }

    /// Where the program's part of the address space ends.
    fn user_end(&self) -> u64 {
        if self.x64 {
            crate::protection::USER_END
        } else {
            1 << 32
        }
    }

    /// Make every page of a range (before the kernel reads or writes
    /// there): none past the program's address space.
    fn touch(&self, address: u64, size: usize) -> bool {
        memory::range_usable(address, size, self.user_end(), |page| self.space.is_mapped(page) || self.fault_in(page))
    }

    /// The program's memory, read: its pages made first, the buffer
    /// after (a length the program got wrong, gigabytes, fails the read,
    /// not the kernel's heap: #336).
    pub(crate) fn read(&self, address: u64, len: usize) -> Option<Vec<u8>> {
        if !self.touch(address, len) {
            return None;
        }
        let mut bytes = vec![0u8; len];
        self.space.read(address, &mut bytes).then_some(bytes)
    }

    pub(crate) fn write(&self, address: u64, bytes: &[u8]) -> bool {
        self.touch(address, bytes.len()) && self.space.write(address, bytes)
    }

    /// Fill `bytes` from `address`: `read` without a list on the heap.
    pub(crate) fn read_into(&self, address: u64, bytes: &mut [u8]) -> bool {
        self.touch(address, bytes.len()) && self.space.read(address, bytes)
    }

    // A value read into a list on the heap was one allocation per read,
    // and so per call (its return address, the thread's last error in
    // its TEB, the arguments on the stack) and more inside most: on this
    // kernel each takes the heap's one lock (#394).
    pub(crate) fn read_u64(&self, address: u64) -> Option<u64> {
        let mut bytes = [0u8; 8];
        self.read_into(address, &mut bytes).then(|| u64::from_le_bytes(bytes))
    }

    pub(crate) fn read_u32(&self, address: u64) -> Option<u32> {
        let mut bytes = [0u8; 4];
        self.read_into(address, &mut bytes).then(|| u32::from_le_bytes(bytes))
    }

    /// A free range of `size` bytes: from `preferred` up (the first free
    /// 64 KiB-aligned place), else from the start of the separate window.
    fn find_free(&self, preferred: u64, size: u64) -> Option<u64> {
        let size = (size + PAGE - 1) & !(PAGE - 1);
        // Below the thunks in 32-bit processes; below NTDLL's image in
        // 64-bit ones (which reach the whole low 4 GiB).
        let reserved = self.reserved.borrow();
        let search = |from: u64| {
            if self.x64 {
                memory::first_free(&reserved, from, size, memory::NTDLL_HANDLE as u64)
            } else {
                // A large-address-aware one's upper 2 GiB too (#250).
                memory::first_free32(&reserved, from, size, THUNK_BASE as u64, self.large_address_aware)
            }
        };
        if preferred != 0 {
            let exact = preferred & !(PAGE - 1);
            if search(exact) == Some(exact) {
                return Some(exact);
            }
        }
        let from = if preferred != 0 { (preferred + 0xFFFF) & !0xFFFF } else { memory::SEPARATE_BASE as u64 };
        search(from).or_else(|| search(memory::SEPARATE_BASE as u64))
    }

    /// Whether the process ends or was ended, looked at without its lock
    /// (it may say so a little late: a thread that sees it later comes
    /// back to the kernel at its next call or interrupt).
    pub(crate) fn ending(&self) -> bool {
        let task = crate::sched::current();
        let pid = task.pid;
        self.ended_flag.load(core::sync::atomic::Ordering::Acquire)
            || pid == 0
            || kobj::terminated(pid)
            // TerminateThread on the thread it runs (#582).
            || otw_vm::kernel::terminate::code_of(task.thread).is_some()
            // SuspendThread on it (#642): it stops in the kernel.
            || otw_vm::kernel::suspend::asked(task.thread)
    }

    /// SuspendThread on the running thread, about to run its own code on
    /// a CPU of its own (stopped there by the timer or a wake-up, or as a
    /// call returns; #642): it stops here, its registers left in
    /// `suspend` for GetThreadContext and the crash dump, without the
    /// lock, until it is resumed, ended (TerminateThread) or its process
    /// ends, and goes on from the registers SetThreadContext gave it, if
    /// it did. Threads taking turns on the first CPU are not held here:
    /// the subsystem does not run them while suspended. With the lock.
    fn hold_if_suspended(&self, regs: &mut UserRegs) {
        use otw_vm::kernel::suspend;
        if !self.parallel || (!suspend::any() && !suspend::any_parked()) {
            return;
        }
        let Some((id, _)) = self.running_thread() else { return };
        let ending = || self.has_ended() || self.terminated();
        if !suspend::holds(id, ending()) {
            // (Registers it left in a wait of a call that has returned.)
            suspend::unpark(id);
            return;
        }
        suspend::park(id, Arch::to_full_registers(regs), false);
        while suspend::holds(id, ending()) {
            otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
        }
        if let Some(full) = suspend::unpark(id) {
            let teb = self.current_tib();
            Arch::from_full_registers(regs, &full, teb, true);
        }
    }

    /// The program's thread the running task runs now, and whether it is
    /// one on a task of its own (a worker); with the lock (none while its
    /// lists are being changed).
    fn running_thread(&self) -> Option<(u32, bool)> {
        if let Some(&(id, _)) = self.workers.try_borrow().ok()?.get(&crate::sched::current_id()) {
            return Some((id, true));
        }
        Some((self.running.try_borrow().ok()?.last().map(|&(id, _)| id).unwrap_or(self.first_thread.get()), false))
    }

    /// Where the running thread ends now, if TerminateThread was called on
    /// it (#582; with the lock): as a thread, with its process (the first
    /// thread alone on the CPU, as with ExitThread there), or later
    /// (inside a callback: once the call that made it returns).
    fn terminated_here(&self) -> Option<otw_vm::kernel::terminate::Ends> {
        if !otw_vm::kernel::terminate::any() {
            return None;
        }
        let (thread, worker) = self.running_thread()?;
        let code = otw_vm::kernel::terminate::code_of(thread)?;
        let beneath = self.running.try_borrow().ok()?.len().saturating_sub(1);
        let levels = self.levels.0.try_borrow().ok()?.get(&crate::sched::current_id()).map_or(0, Vec::len);
        Some(otw_vm::kernel::terminate::ends(code, worker, beneath, levels))
    }

    /// [`terminated_here`], as the stop the running thread makes now.
    fn end_terminated(&self, regs: &mut UserRegs) -> Option<Stop> {
        match self.terminated_here()? {
            otw_vm::kernel::terminate::Ends::Thread(code) => Some(Stop::ThreadExited(code)),
            otw_vm::kernel::terminate::Ends::First(code) => Some(self.first_thread_ends(regs, code)),
            otw_vm::kernel::terminate::Ends::Later => None,
        }
    }

    /// The first thread ends as a thread, with `code` (#594): the process
    /// goes on while it has other threads (the subsystem runs them, or
    /// waits for them, until none is left), and ends with the last one's
    /// code (unless it ended otherwise meanwhile). With the lock.
    fn first_thread_ends(&self, regs: &mut UserRegs, code: u32) -> Stop {
        let code = {
            let mut memory = NativeMemory { runner: self, regs };
            self.syscalls.first_thread_ended(&mut memory, code)
        };
        self.end(Ended::Exited(code));
        Stop::Ended
    }

    /// Before the lock is taken for a system call (#583): a call that ends
    /// the whole process (ExitProcess, TerminateProcess or
    /// NtTerminateProcess on the process itself, the C runtime's `exit`)
    /// marks it as exiting with its code, so that the watch over ending
    /// processes gives it up if another of its threads keeps its lock in
    /// a call for good (the call waits for that lock: on Windows it would
    /// have ended every other thread first). `thunk`: the import called;
    /// `registers`: its first two arguments in registers (64-bit), `sp`
    /// its stack pointer at the call (32-bit: the arguments above the
    /// return address). Only what never changes while the program runs
    /// (its imports) and the thread's own stack are read.
    pub(crate) fn note_exit_call(&self, thunk: u64, registers: [u64; 2], sp: u64) {
        let index = thunk.wrapping_sub(THUNK_BASE as u64) / THUNK_STRIDE as u64;
        let Some(entry) = self.entries.get(index as usize).filter(|e| e.thunk_va as u64 == thunk) else { return };
        let Some(name) = entry.name.as_str() else { return };
        let args = if self.x64 {
            registers
        } else {
            let mut words = [0u8; 8];
            if !self.space.read(sp + 4, &mut words) {
                return;
            }
            [u32::from_le_bytes(words[..4].try_into().unwrap()) as u64, u32::from_le_bytes(words[4..].try_into().unwrap()) as u64]
        };
        // TerminateThread on another thread of the process, by a handle of
        // its own (#595): the thread is marked now, without the lock, which
        // another thread may keep in a call for good (the watch over
        // ending processes then gives the process up, as for another
        // process's TerminateThread, #582).
        if otw_vm::kernel::terminate::note_terminate_call(self.pid, crate::sched::current().thread, name, args).is_some() {
            return;
        }
        let Some(code) = otw_vm::kernel::terminate::exit_call(name, args) else { return };
        if !self.ended_flag.load(core::sync::atomic::Ordering::Acquire) && !self.exit_asked.swap(true, core::sync::atomic::Ordering::AcqRel) {
            self.exit.store(code, core::sync::atomic::Ordering::Release);
        }
    }

    pub(crate) fn end(&self, how: Ended) {
        let mut ended = self.ended.borrow_mut();
        if ended.is_none() {
            let code = match &how {
                Ended::Exited(code) | Ended::Terminated(code) | Ended::Crashed(code) => *code,
                Ended::Failed(_) => 0xC000_0005,
                Ended::Missing(missing) => missing.status(),
            };
            self.exit.store(code, core::sync::atomic::Ordering::Release);
            *ended = Some(how);
            self.ended_flag.store(true, core::sync::atomic::Ordering::Release);
            drop(ended);
            self.kick_workers();
        }
    }

    /// Make threads running program code on other CPUs come back to the
    /// kernel (and see that the process ends).
    fn kick_workers(&self) {
        if self.workers.borrow().is_empty() {
            return;
        }
        let me = apic::cpu_index();
        for index in (0..apic::cpu_count()).filter(|&i| i != me) {
            apic::wake_cpu(index);
        }
    }

    fn is_worker(&self) -> bool {
        self.workers.borrow().contains_key(&crate::sched::current_id())
    }

    fn has_ended(&self) -> bool {
        self.ended.borrow().is_some()
    }

    pub(crate) fn interrupted(&self) -> bool {
        otw_vm::win32::console::has_pending()
    }

    /// Another process (or the desktop, at log off) ended this one.
    fn terminated(&self) -> bool {
        // Its state is the subsystem's: only with the lock.
        if !self.lock.held() {
            static SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
                log!("OTW kernel: [lock] a process's state looked at without its lock");
            }
            return false;
        }
        self.state.try_borrow().is_ok_and(|state| kobj::terminated(state.pid))
    }

    fn fail(&self, why: String) -> Stop {
        self.end(Ended::Failed(why));
        Stop::Ended
    }

    pub(crate) fn fail_step(&self, why: String) -> UserStep {
        self.end(Ended::Failed(why));
        UserStep::Ended
    }

    /// Run program code from `regs` until the process ends, a callback
    /// returns, or the thread waits or ends.
    fn execute(&self, regs: &mut UserRegs) -> Stop {
        loop {
            // SuspendThread on this thread (#642): it stops before its
            // code runs on (from where the timer stopped it, or where a
            // call returns).
            self.hold_if_suspended(regs);
            if self.has_ended() {
                return Stop::Ended;
            }
            // TerminateThread on this thread (#582): no more of its code
            // runs (a call it was in has returned).
            if let Some(stop) = self.end_terminated(regs) {
                return stop;
            }
            // Program code runs without the subsystem's lock.
            let depth = self.lock.release_all();
            if depth == 0 {
                static SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
                if !SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
                    log!("OTW kernel: [lock] program code entered without the lock, in {:?}", crate::profile::name(crate::sched::current().tag));
                }
            }
            let preempted = Arch::step_unlocked(self, regs);
            // Nothing of the process's own (its state, its RefCells: not
            // thread-safe) is touched before the lock is taken again:
            // another thread of the process may be in the subsystem, in
            // the middle of a `borrow_mut`.
            {
                let _tag = crate::profile::on().then(|| crate::sched::tagged(crate::profile::tag("[lock]")));
                self.lock.reacquire(depth);
            }
            if crate::profile::on() {
                self.lock.note_doing(Arch::exit_doing(regs));
            }
            // Ended from outside (TerminateProcess, its user logging off):
            // no more of its code runs.
            if self.terminated() {
                let code = kobj::exit_code(self.state.try_borrow().map_or(0, |s| s.pid)).unwrap_or(0);
                self.end(Ended::Terminated(code));
                return Stop::Ended;
            }
            // TerminateThread on this thread (#582): it ends where it was,
            // in its own code or on its way into a call.
            if let Some(stop) = self.end_terminated(regs) {
                return stop;
            }
            if otw_vm::win32::console::has_pending() {
                let mut memory = NativeMemory { runner: self, regs };
                if let Some(code) = self.syscalls.interrupted(&mut memory) {
                    if !self.has_ended() {
                        self.end(Ended::Exited(code));
                    }
                }
                if self.has_ended() {
                    return Stop::Ended;
                }
            }
            if preempted {
                // (Or the program is ending.)
                continue;
            }
            let stop = match Arch::step_sync(self, regs) {
                UserStep::Resume => None,
                UserStep::SystemCall { thunk } => {
                    let me = (self.current_thread(), regs as *const UserRegs);
                    self.in_call.borrow_mut().push(me);
                    let stop = self.system_call(regs, thunk);
                    self.in_call.borrow_mut().retain(|&(_, at)| at != me.1);
                    stop
                }
                UserStep::CallbackReturn(value) => Some(Stop::Returned(value)),
                UserStep::Ended => Some(Stop::Ended),
            };
            if let Some(stop) = stop {
                return stop;
            }
        }
    }

    /// A 64-bit program's call that needs nothing of the process
    /// (`win32::lockless`: a clock, random bytes), answered without the
    /// process's lock: returns `(value, return_address)` if handled. Only
    /// what never changes while the program runs (its imports, whether it
    /// is 64-bit) and the thread's own stack are touched: no RefCell of
    /// the process, no page made or copied.
    pub(crate) fn lockless_call(
        &self,
        thunk: u64,
        teb: u64,
        args: &[u64],
        stack_ret_sp: Option<u64>,
    ) -> Option<(u64, u64)> {
        let mut out_val = 0;
        let mut ret_addr = 0;
        let outcome = self.try_lockless_call(thunk, teb, args, stack_ret_sp, &mut out_val, &mut ret_addr);
        if crate::profile::on() {
            LOCKLESS[outcome as usize].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        (outcome == Lockless::Answered).then_some((out_val, ret_addr))
    }

    fn try_lockless_call(
        &self,
        thunk: u64,
        teb: u64,
        args: &[u64],
        stack_ret_sp: Option<u64>,
        out_val: &mut u64,
        ret_addr: &mut u64,
    ) -> Lockless {
        if !self.x64 {
            return Lockless::NotHandled;
        }
        let index = thunk.wrapping_sub(THUNK_BASE as u64) / THUNK_STRIDE as u64;
        if self.entries.get(index as usize).is_none_or(|e| e.thunk_va as u64 != thunk) {
            return Lockless::NoEntry;
        }
        let code = self.lockless.get(index as usize).map_or(otw_vm::win32::lockless::NOT_HANDLED, |c| c.load(core::sync::atomic::Ordering::Acquire));
        let Some(name) = otw_vm::win32::lockless::name_of(code) else { return Lockless::NotHandled };
        // The thread's stack (its TEB's StackLimit..StackBase): the only
        // memory such a call reads or writes (no other thread frees it
        // while this one is in a call).
        let mut word = [0u8; 16];
        if teb == 0 || !self.space.read(teb + 8, &mut word) {
            return Lockless::NoTeb;
        }
        let base = u64::from_le_bytes(word[..8].try_into().unwrap());
        let limit = u64::from_le_bytes(word[8..].try_into().unwrap());
        let mut memory = StackMemory { space: &self.space, low: limit, high: base };
        // The thread's id (its ClientId: `init_teb64`), for `_errno`.
        let mut id = [0u8; 4];
        let thread = if self.space.read(teb + 0x48, &mut id) { u32::from_le_bytes(id) } else { 0 };
        let return_address = match stack_ret_sp {
            Some(esp) => {
                let Some(addr) = otw_vm::win32::lockless::Memory::read(&mut memory, esp, 8)
                    .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                else {
                    return Lockless::OffStack;
                };
                addr
            }
            None => 0,
        };
        // A call taking more than the registers hold (MultiByteToWideChar's
        // six): on x64 the rest are on the stack above the return address
        // and the four slots of home space.
        let mut all = [0u64; 8];
        let wanted = otw_vm::win32::lockless::arg_count(name);
        let args = if wanted <= args.len() {
            args
        } else {
            let Some(sp) = stack_ret_sp else { return Lockless::NotHandled };
            let Some(bytes) = otw_vm::win32::lockless::Memory::read(&mut memory, sp + 0x28, (wanted - 4) * 8) else {
                return Lockless::OffStack;
            };
            all[..4].copy_from_slice(&args[..4]);
            for (slot, word) in all[4..wanted].iter_mut().zip(bytes.chunks_exact(8)) {
                *slot = u64::from_le_bytes(word.try_into().unwrap());
            }
            &all[..wanted]
        };
        let value = if name.starts_with("WakeByAddress") {
            // (Threads that come off the CPU to wait, without tasks of
            // their own, are not all counted as waiting: the usual way.)
            if !self.parallel {
                return Lockless::NotHandled;
            }
            let value = otw_vm::win32::lockless::wake_by_address(name, args, &self.address_waiters);
            if crate::profile::on() {
                LOCKLESS_WAKES[usize::from(value.is_none())].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            }
            value
        } else if name.starts_with("OutputDebugString") {
            otw_vm::win32::lockless::debug_string(name, args, &self.vectored_handlers, &mut memory)
        } else if otw_vm::win32::lockless::heap_function(name) {
            otw_vm::win32::lockless::heap_call(name, args, &self.heap, thread, &mut memory)
        } else {
            otw_vm::win32::lockless::call(name, args, &mut memory)
        };
        let Some(value) = value else { return Lockless::Refused };
        *out_val = value;
        *ret_addr = return_address;
        Lockless::Answered
    }

    /// Code was to run in a page that keeps data from running (DEP): let
    /// it if the page is code (the kernel's thunks, an image's code
    /// section, memory the program made executable), as the subsystem
    /// knows; false if it is data (an access violation).
    pub(crate) fn may_run(&self, regs: &mut UserRegs, address: u64) -> bool {
        if !self.space.keeps_data_from_running() {
            // DEP was turned off while the program ran
            // (SetProcessDEPPolicy): its pages keep their no-execute bit
            // until code runs there.
            return self.space.may_execute(address) || self.space.allow_execute(address);
        }
        if self.space.may_execute(address) {
            // Another CPU let it meanwhile.
            return true;
        }
        let (start, end) = self.code.get();
        let allowed = if (address >= start && address < end) || address & !(PAGE - 1) == CALLBACK_RETURN {
            true
        } else {
            let answer = {
                let mut memory = NativeMemory { runner: self, regs };
                self.syscalls.page_executable(&mut memory, address)
            };
            // What the subsystem does not describe runs, but stacks and
            // thread blocks.
            answer.unwrap_or_else(|| !self.data.borrow().iter().any(|&(s, e)| address >= s && address < e))
        };
        if !allowed {
            log!("OTW kernel: {}", otw_vm::kernel::pe::dep_violation(&self.name, address));
            return false;
        }
        self.space.allow_execute(address)
    }

    /// Log module-symbolised stack frames, unmapped/shared address info,
    /// and pointed-to ASCII strings when a user-mode fault occurs.
    pub(crate) fn log_fault_context(&self, at: u64, address: u64, sp: u64, named_regs: &[(&str, u64)]) {
        let gone: Vec<(u64, u64)> =
            self.unmapped.borrow().iter().copied().filter(|&(s, e)| address >= s && address < e).collect();
        let shared: Vec<(u64, u64, Option<u64>)> = self
            .shared
            .borrow()
            .iter()
            .filter(|(&va, &(size, alias, _))| {
                (address >= va && address < va + size) || alias.is_some_and(|l| address >= l && address < l + size)
            })
            .map(|(&va, &(size, alias, _))| (va, size, alias))
            .collect();
        log!("[eh] {address:#x}: reserved {}, unmapped earlier {gone:x?}, shared {shared:x?}", self.reserved_at(address));
        let stack: Vec<u64> = (0..24).filter_map(|i| self.read_u64(sp + i * 8)).filter(|&v| v >= 0x1_0000).collect();
        let modules = self.modules.borrow();
        let name = |v: u64| -> String {
            modules
                .iter()
                .find(|m| v >= m.image_base as u64 && v < m.image_base as u64 + m.size as u64)
                .map(|m| alloc::format!("{}+{:#x}", m.name, v - m.image_base as u64))
                .unwrap_or_else(|| alloc::format!("{v:#x}"))
        };
        let named: Vec<String> = stack.iter().map(|&v| name(v)).collect();
        log!("[eh] at {}; stack {}", name(at), named.join(" "));
        drop(modules);
        for &(reg_name, v) in named_regs {
            if let Some(bytes) = self.read(v, 96) {
                let text: String = bytes
                    .iter()
                    .take_while(|&&b| b != 0)
                    .map(|&b| if (32..127).contains(&b) { b as char } else { '.' })
                    .collect();
                log!("[eh] {reg_name} -> {text:?}");
            }
        }
    }

    /// The last `n` calls made, by name, oldest first.
    fn recent_calls(&self, n: usize) -> Vec<String> {
        let recent = self.recent.borrow();
        let skip = recent.len().saturating_sub(n);
        recent.iter().skip(skip).map(|&i| self.syscalls.describe(&self.entries[i].dll, &self.entries[i].name)).collect()
    }

    /// The program called an import: run it in the subsystem.
    fn system_call(&self, regs: &mut UserRegs, thunk: u64) -> Option<Stop> {
        let index = thunk.wrapping_sub(THUNK_BASE as u64) / THUNK_STRIDE as u64;
        let Some(entry) = self
            .entries
            .get(index as usize)
            .filter(|e| e.thunk_va as u64 == thunk)
            .or_else(|| self.entries.iter().find(|e| e.thunk_va as u64 == thunk))
        else {
            return Some(self.fail(format!("a system call from {thunk:#x}, not an import")));
        };
        self.api_calls.set(self.api_calls.get() + 1);
        // Named if the kernel stops while it serves the call (#348).
        let _call = crate::sched::calling(entry as *const IatEntry as usize, self as *const Runner as usize);
        let index = (entry as *const IatEntry as usize - self.entries.as_ptr() as usize) / core::mem::size_of::<IatEntry>();
        if let Some(code) = self.lockless.get(index).filter(|c| c.load(core::sync::atomic::Ordering::Relaxed) == otw_vm::win32::lockless::UNKNOWN) {
            // (Its next calls go without the lock, if it is one of those.)
            code.store(otw_vm::win32::lockless::code(&self.syscalls.describe(&entry.dll, &entry.name)), core::sync::atomic::Ordering::Release);
        }
        let _tag = crate::profile::on().then(|| {
            let mut tags = self.tags.borrow_mut();
            if tags[index] == 0 {
                tags[index] = crate::profile::tag(&self.syscalls.describe(&entry.dll, &entry.name));
            }
            // What the lock's holder does, for a thread waiting long for it.
            self.lock.note_doing(unsafe { &*(tags[index] as *const &'static str) });
            crate::sched::tagged(tags[index])
        });
        {
            let mut recent = self.recent.borrow_mut();
            if recent.len() >= 40 {
                recent.pop_front();
            }
            if self.trace_status {
                let described = self.syscalls.describe(&entry.dll, &entry.name);
                let short: String = described.rsplit('!').next().unwrap_or("").into();
                *self.counts.borrow_mut().entry(short.clone()).or_default() += 1;
                let mut last = self.last_call.borrow_mut();
                if last.0.back() != Some(&short) {
                    if last.0.len() >= 8 {
                        last.0.pop_front();
                    }
                    last.0.push_back(short);
                }
                last.1 = crate::apic::now_us();
                last.2 += 1;
                self.last_rsp.set(Arch::stack_pointer(regs));
            }
            recent.push_back(index);
        }
        // A thread that has left a callback without returning from it
        // (#459): the levels it left end first, and the call is made again
        // where the thread is.
        if self.leave_left_levels(regs, thunk) {
            return Some(Stop::Returned(0));
        }
        let x64 = self.x64;
        let Some(return_address) = Arch::read_return_address(self, regs, x64) else {
            return Some(self.fail(format!("no return address for {}", entry.dll)));
        };
        let kernel_entry = entry.dll == KERNEL_DLL;
        if kernel_entry && entry.name.as_str() == Some(THREAD_RETURN) {
            // A thread returned from its start routine.
            let code = Arch::return_value(regs) as u32;
            if self.running.borrow().len() > 1 || self.is_worker() {
                return Some(Stop::ThreadExited(code));
            }
            // The first thread: the process goes on while it has others
            // (#594).
            return Some(self.first_thread_ends(regs, code));
        }
        let arg_count = if kernel_entry {
            Some(2)
        } else if x64 {
            self.syscalls.arg_count64(&entry.dll, &entry.name)
        } else {
            self.syscalls.arg_count(&entry.dll, &entry.name)
        };
        let Some(arg_count) = arg_count else {
            // A function OTW lacks: a 64-bit program goes on when the
            // subsystem stubs it (OTW_STUB_MISSING, which this kernel
            // sets: `otw_vm::win32::stubs` records it, logs it the first
            // time and chooses a value that fails the function's way).
            let stubbed = if x64 {
                let syscalls = self.syscalls.clone();
                let mut memory = NativeMemory { runner: self, regs };
                syscalls.missing(&mut memory, &entry.dll, &entry.name)
            } else {
                None
            };
            if let Some(value) = stubbed {
                Arch::complete_call(regs, true, return_address, &ApiOutcome::wide(value, 0));
                return None;
            }
            // Windows would not have started it: the entry point is not
            // there. The program ends, saying which.
            let described = self.syscalls.describe(&entry.dll, &entry.name);
            let (dll, name) = described.split_once('!').unwrap_or((entry.dll.as_str(), described.as_str()));
            let missing = otw_vm::win32::dlls::Missing::EntryPoint { dll: String::from(dll), name: String::from(name) };
            self.end(Ended::Missing(missing));
            return Some(Stop::Ended);
        };
        // On the stack (a call with more spills to the heap): every
        // system call reads its arguments, and a list on the heap for each
        // was calls to the kernel heap's one lock (#390).
        let mut inline = [0u64; Args::INLINE];
        let mut spilled: Vec<u64> = Vec::new();
        let args: &mut [u64] = if arg_count <= Args::INLINE {
            &mut inline[..arg_count]
        } else {
            spilled.resize(arg_count, 0);
            &mut spilled
        };
        for (i, slot) in args.iter_mut().enumerate() {
            match Arch::read_arg(self, regs, x64, i) {
                Some(v) => *slot = v,
                None => return Some(self.fail(format!("cannot read argument {i} of {}", entry.dll))),
            }
        }
        let args: &[u64] = args;
        let named = |list: &Option<String>| list.as_deref().zip(entry.name.as_str()).is_some_and(|(list, name)| otw_vm::kernel::contain::names_in(list, &self.name, name));
        if named(&self.no_memory) {
            // OTW_TEST_NO_MEMORY: a block the heap cannot give, asked for
            // in the middle of the call (the process's state borrowed), as
            // a program's numbers once did (#336): only the program ends.
            let _state = self.state.borrow_mut();
            let block: Vec<u8> = Vec::with_capacity(1 << 40);
            core::hint::black_box(&block);
        }
        if named(&self.panic_in) {
            // OTW_TEST_PANIC: a bug in the call's code, the process's
            // state borrowed (#365): only the program ends.
            let _state = self.state.borrow_mut();
            otw_vm::kernel::contain::panic_on_purpose();
        }
        if named(&self.spin_in) {
            // OTW_TEST_SPIN: a call that loops for good without ever
            // waiting or looking whether its process ends, the process's
            // state borrowed and the heap taken again and again (#572):
            // ended from outside, the process is given up and this thread
            // stops where the timer finds it.
            log!("OTW kernel: OTW_TEST_SPIN: {} loops for good in {}", self.name, otw_vm::kernel::iat::call_name(entry));
            let _state = self.state.borrow_mut();
            otw_vm::kernel::contain::spin_on_purpose();
        }
        let first_args = [0, 1, 2, 3].map(|i| args.get(i).copied().unwrap_or(0));
        let started = self.trace_status.then(crate::apic::now_us);
        let outcome = {
            let mut memory = NativeMemory { runner: self, regs };
            if kernel_entry && x64 {
                // The 64-bit dispatcher is the subsystem's (it unwinds
                // through the modules' function tables).
                let name = ImportName::ByName(String::from("OTW_DispatchException64"));
                self.syscalls.call(&mut memory, "KERNEL32.dll", &name, &Args::from_wide(args, true), return_address as u32)
            } else if kernel_entry {
                // With the process's vectored handlers and top-level filter.
                let handlers = self.syscalls.exception_handlers();
                let syscalls = &self.syscalls;
                let (record, context) = (args[0], args[1]);
                Some(eh::dispatcher_reporting(&mut memory, record as u32, context as u32, &handlers, &mut |memory| {
                    syscalls.unhandled_exception(memory, record, context)
                }))
            } else {
                self.syscalls.call(&mut memory, &entry.dll, &entry.name, &Args::from_wide(args, x64), return_address as u32)
            }
        };
        if let Some(started) = started {
            let took = crate::apic::now_us() - started;
            let described = self.syscalls.describe(&entry.dll, &entry.name);
            let short: String = described.rsplit('!').next().unwrap_or("").into();
            let mut times = self.times.borrow_mut();
            let t = times.entry(short).or_default();
            t.0 += 1;
            t.1 += took;
            t.2 = t.2.max(took);
        }
        if self.has_ended() {
            return Some(Stop::Ended);
        }
        // The thread waits, or ends.
        match self.signal.take() {
            Some(Signal::Suspend) => {
                // Make the same call again when it next runs.
                Arch::set_pc(regs, thunk);
                return Some(Stop::Suspended);
            }
            Some(Signal::Exit(code)) => return Some(Stop::ThreadExited(code)),
            None => {}
        }
        // Exception handling continues elsewhere: here, or in an outer
        // level (this callback ends).
        let pending = *self.resume.borrow();
        if let Some(resume) = pending {
            let here = self.levels.borrow().last().is_none_or(|&boundary| (resume.esp as u64) < boundary);
            if !here {
                return Some(Stop::Returned(0));
            }
            self.resume.borrow_mut().take();
            let full = self.resume_full.borrow_mut().take();
            Arch::apply_resume(regs, self.current_tib(), resume, full);
            return None;
        }
        let Some(outcome) = outcome else {
            return Some(self.fail(format!("{} failed", self.syscalls.describe(&entry.dll, &entry.name))));
        };
        if let Some(code) = outcome.exit_code {
            self.end(Ended::Exited(code));
            return Some(Stop::Ended);
        }
        if outcome.value == 0 && outcome.wide.unwrap_or(0) == 0 {
            if let Some(name) = entry.name.as_str() {
                if matches!(name, "VirtualAlloc" | "VirtualAllocEx" | "HeapAlloc" | "HeapReAlloc" | "malloc" | "calloc" | "realloc" | "_aligned_malloc" | "VirtualAlloc2" | "MapViewOfFile" | "MapViewOfFileEx" | "CreateFileMappingW") {
                    log!("[mem] {name} failed: {first_args:x?}");
                }
            }
        }
        Arch::complete_call(regs, x64, return_address, &outcome);
        None
    }

    /// A system call at `thunk` from a thread whose stack pointer is at or above
    /// its innermost callback level's boundary, on its own stack
    /// (`levels::left_level`): it has left that level without returning
    /// (CoreCLR going on after a catch from inside the exception handler
    /// this kernel called, a `longjmp` out of a window procedure). The
    /// resume this sets has the call made again, with these registers, in
    /// the level the thread is in; true when the level ends (as for a
    /// resume that belongs further out). Left counted inside the level,
    /// the thread could never come off the CPU (#459).
    fn leave_left_levels(&self, regs: &UserRegs, thunk: u64) -> bool {
        let sp = Arch::stack_pointer(regs);
        let Some(boundary) = self.levels.borrow().last().copied() else { return false };
        if sp < boundary || self.resume.borrow().is_some() {
            return false;
        }
        // NT_TIB's StackBase and StackLimit.
        let tib = self.current_tib();
        let bounds = if self.x64 {
            self.read_u64(tib + 8).zip(self.read_u64(tib + 0x10))
        } else {
            self.read_u32(tib + 4).map(u64::from).zip(self.read_u32(tib + 8).map(u64::from))
        };
        let Some((base, limit)) = bounds else { return false };
        if !otw_vm::kernel::levels::left_level(Some(boundary), sp, limit, base) {
            return false;
        }
        if self.x64 {
            let mut full = Arch::to_full_registers(regs);
            full.rip = thunk;
            full.arm64_pc = thunk;
            *self.resume.borrow_mut() = Some(Arch::resume_from_full(&full));
            *self.resume_full.borrow_mut() = Some(full);
        } else {
            let mut resume = Arch::longjmp_resume(regs);
            resume.eip = thunk as u32;
            *self.resume.borrow_mut() = Some(resume);
        }
        true
    }

    /// Call program code at `function` with `args` (from a system call
    /// made with `caller`), returning what it returns.
    fn call(&self, caller: &UserRegs, function: u64, args: &[u64], ebp: Option<u64>, ecx: Option<u64>) -> Option<u64> {
        self.call_vector(caller, function, args, &[], ebp, ecx).map(|(value, _)| value)
    }

    /// A call with floating-point arguments besides (vector register,
    /// bits): what it returned, and its floating-point result
    /// (`ArchProcess::float_result`: XMM0, V0, or a 32-bit call's ST0).
    fn call_vector(&self, caller: &UserRegs, function: u64, args: &[u64], vectors: &[(usize, u64)], ebp: Option<u64>, ecx: Option<u64>) -> Option<(u64, u64)> {
        if self.levels.borrow().len() >= MAX_DEPTH {
            return None;
        }
        // The level is the caller's stack pointer (its return address, for
        // unwinding through the callback); the callback runs below it.
        let boundary = Arch::stack_pointer(caller);
        let mut regs = Arch::setup_callback(self, caller, function, args, ebp, ecx);
        for &(index, bits) in vectors {
            Arch::set_vector(&mut regs, index, bits);
        }
        self.levels.borrow_mut().push(boundary);
        let stop = self.execute(&mut regs);
        self.levels.borrow_mut().pop();
        match stop {
            // The program jumped out of this callback (a longjmp past it, as
            // MSVC's SE translator guard does; CoreCLR resuming after a catch
            // with its own context restore, #437) and then returned from an
            // outer one: that one returns, with these registers (every one
            // of them in a 64-bit process).
            Stop::Returned(_) if Arch::stack_pointer(&regs) > boundary && self.resume.borrow().is_none() => {
                if self.x64 {
                    let mut full = Arch::to_full_registers(&regs);
                    // (On at the sentinel, which ends the outer level.)
                    full.rip = CALLBACK_RETURN;
                    full.arm64_pc = CALLBACK_RETURN;
                    *self.resume.borrow_mut() = Some(Arch::resume_from_full(&full));
                    *self.resume_full.borrow_mut() = Some(full);
                } else {
                    *self.resume.borrow_mut() = Some(Arch::longjmp_resume(&regs));
                }
                None
            }
            Stop::Returned(value) => Some((value, Arch::float_result(&regs, self.x64))),
            _ => None,
        }
    }

    /// Give a thread its copies of the TLS templates; the range they are
    /// in (as reserved).
    fn install_tls(&self, teb: u64) -> Option<(u64, u64)> {
        let tls = self.tls.borrow();
        if tls.is_empty() {
            return None;
        }
        let width = if self.x64 { 8 } else { 4 };
        let array = (tls.len() as u64 * width + 15) & !15;
        let total = array + tls.iter().map(|t| (t.len() as u64 + 15) & !15).sum::<u64>();
        let block = self.find_free(0x1000_0000, total.max(1))?;
        self.reserve(block, total.max(1));
        let mut cursor = block + array;
        for (index, template) in tls.iter().enumerate() {
            self.write(cursor, template);
            self.write(block + index as u64 * width, &cursor.to_le_bytes()[..width as usize]);
            cursor += (template.len() as u64 + 15) & !15;
        }
        let slot = if self.x64 { teb + 0x58 } else { teb + 0x2C };
        self.write(slot, &block.to_le_bytes()[..width as usize]);
        Some((block, (block + total.max(1) + PAGE - 1) & !(PAGE - 1)))
    }

    /// A thread ended: its stack, thread block and TLS block go back (no
    /// longer reserved, their pages unmapped). They stayed, a megabyte of
    /// address space and the pages it touched for each thread VLC made
    /// (several a second while it plays), and each CreateThread looked
    /// through more of them for a free range (#220).
    fn release_thread(&self, id: u32) {
        let Some(ranges) = self.thread_ranges.borrow_mut().remove(&id) else { return };
        for (start, end) in ranges {
            {
                let mut reserved = self.reserved.borrow_mut();
                let Some(at) = reserved.iter().position(|&r| r == (start, end)) else { continue };
                reserved.swap_remove(at);
            }
            self.data.borrow_mut().retain(|&r| r != (start, end));
            self.space.unmap(start, end - start);
        }
    }

    /// A module loaded later has TLS: every thread gets a longer array with
    /// a block for it. Returns its index.
    fn add_tls(&self, template: &[u8]) -> Option<u32> {
        let index = {
            let mut tls = self.tls.borrow_mut();
            tls.push(template.to_vec());
            tls.len() as u64 - 1
        };
        let width = if self.x64 { 8 } else { 4 };
        let tibs = crate::tls_threads::thread_blocks(
            self.running.borrow().iter().map(|&(_, tib)| tib),
            self.waiting.borrow().iter().map(|t| t.tib),
            self.workers.borrow().values().map(|&(_, tib)| tib),
        );
        for tib in tibs {
            let slot = if self.x64 { tib + 0x58 } else { tib + 0x2C };
            let old = self.read(slot, width as usize).map(|b| {
                let mut v = [0u8; 8];
                v[..width as usize].copy_from_slice(&b);
                u64::from_le_bytes(v)
            })?;
            let size = (index + 1) * width;
            let total = size + 16 + template.len() as u64;
            let array = self.find_free(0x1000_0000, total)?;
            self.reserve(array, total);
            if old != 0 && index > 0 {
                let previous = self.read(old, (index * width) as usize)?;
                self.write(array, &previous);
            }
            let block = (array + size + 15) & !15;
            self.write(block, template);
            self.write(array + index * width, &block.to_le_bytes()[..width as usize]);
            self.write(slot, &array.to_le_bytes()[..width as usize]);
        }
        Some(index as u32)
    }

    fn init_teb64(&self, teb: u64, top: u64, bottom: u64, thread: u32) {
        let peb = TIB_BASE as u64 + 0x2000;
        let pid = self.syscalls.process_id() as u64;
        for (offset, value) in [(0x00u64, u64::MAX), (0x08, top), (0x10, bottom), (0x30, teb), (0x40, pid), (0x48, thread as u64), (0x60, peb)] {
            self.write(teb + offset, &value.to_le_bytes());
        }
    }

    /// The running task runs this program's code with thread block `tib`.
    fn set_thread_block(&self, tib: u64) {
        Arch::set_thread_block(self.space.root, self.x64, tib);
    }

    /// The running thread (a worker's own, or the innermost of the first
    /// CPU's nesting).
    fn current_thread(&self) -> u32 {
        if let Some(&(id, _)) = self.workers.borrow().get(&crate::sched::current_id()) {
            return id;
        }
        self.running.borrow().last().map(|&(id, _)| id).unwrap_or(self.first_thread.get())
    }

    /// Thread `id`'s registers off the CPU (#508): waiting to be run again
    /// (in a call, made again then, or not started yet), or in a call on
    /// a CPU of its own or under the running thread. In a call: where it
    /// returns.
    fn thread_registers(&self, id: u32) -> Option<FullRegisters> {
        if id == self.current_thread() {
            return None;
        }
        let (mut full, in_call) = if let Some(thread) = self.waiting.borrow().iter().find(|t| t.id == id) {
            let pc = Arch::to_full_registers(&thread.regs);
            let at = if cfg!(target_arch = "aarch64") { pc.arm64_pc } else { pc.rip };
            (pc, self.entries.iter().any(|e| e.thunk_va as u64 == at))
        } else {
            // On a CPU of its own, stopped by SuspendThread in its own
            // code (#642): the registers it stopped with.
            let Some(&(_, regs)) = self.in_call.borrow().iter().rev().find(|&&(t, _)| t == id) else {
                return otw_vm::kernel::suspend::parked(id).map(|parked| parked.registers);
            };
            // SAFETY: the thread is in its call, which it cannot leave
            // without the lock this thread holds: its registers stay.
            (Arch::to_full_registers(unsafe { &*regs }), true)
        };
        if in_call {
            let x64 = self.x64;
            otw_vm::kernel::memory::at_call_return(&mut full, x64, cfg!(target_arch = "aarch64"), &mut |at| {
                if x64 { self.read_u64(at) } else { self.read_u32(at).map(u64::from) }
            });
        }
        Some(full)
    }

    /// Thread `id`'s thread block.
    fn thread_teb(&self, id: u32) -> Option<u64> {
        if let Some(thread) = self.waiting.borrow().iter().find(|t| t.id == id) {
            return Some(thread.tib);
        }
        if let Some(&(_, tib)) = self.running.borrow().iter().find(|&&(t, _)| t == id) {
            return Some(tib);
        }
        self.workers.borrow().values().find(|&&(t, _)| t == id).map(|&(_, tib)| tib)
    }

    pub(crate) fn current_tib(&self) -> u64 {
        if let Some(&(_, tib)) = self.workers.borrow().get(&crate::sched::current_id()) {
            return tib;
        }
        self.running.borrow().last().map(|&(_, tib)| tib).unwrap_or(TIB_BASE as u64)
    }

    fn create_thread(&self, entry: u64, param: u64, stack_size: u64) -> Option<u32> {
        let stack_size = (stack_size.clamp(0x1_0000, 0x100_0000) + PAGE - 1) & !(PAGE - 1);
        let stack = self.find_free(0x1000_0000, stack_size)?;
        self.reserve(stack, stack_size);
        let tib_size = if self.x64 { TEB64_SIZE } else { PAGE };
        let tib = self.find_free(0x1000_0000, tib_size)?;
        self.reserve(tib, tib_size);
        {
            let mut data = self.data.borrow_mut();
            data.push((stack, stack + stack_size));
            data.push((tib, tib + tib_size));
        }
        let top = stack + stack_size;
        let local = self.next_thread.get();
        self.next_thread.set(local + 1);
        let id = self.syscalls.new_thread_id(local);
        if self.x64 {
            self.init_teb64(tib, top, stack, id);
        } else {
            // A copy of the first thread's TIB with its own exception
            // chain, stack bounds, self pointer and (NT programs, #112)
            // ClientId naming it.
            let first = self.read(TIB_BASE as u64, PAGE as usize)?;
            let client_id = layout::tib32_client_id(self.syscalls.windows_version().0 >= 5, self.syscalls.process_id(), id);
            self.write(tib, &layout::thread_tib32(&first, top as u32, stack as u32, tib as u32, client_id));
        }
        let regs = Box::new(Arch::init_thread_regs(self, self.x64, tib, top, entry, Some(param), self.thread_return));
        let mut ranges = alloc::vec![(stack, stack + stack_size), (tib, tib + tib_size)];
        ranges.extend(self.install_tls(tib));
        self.thread_ranges.borrow_mut().insert(id, ranges);
        if self.parallel {
            // A task of its own, on whichever CPU is free.
            let runner = self as *const Runner as usize;
            // (Its process from the start: a thread that finds the lock
            // of its process abandoned is given up by it, #349.)
            let pid = crate::sched::current().pid;
            // (Counted before it can run, #364.)
            self.threads.started();
            let task = crate::sched::spawn(move || {
                crate::sched::current().pid = pid;
                worker_main(runner, id, regs, tib)
            });
            self.workers.borrow_mut().insert(task, (id, tib));
            return Some(id);
        }
        self.waiting.borrow_mut().push(Thread { id, regs, tib, levels: Vec::new() });
        Some(id)
    }

    /// Run a waiting thread until it waits again or ends.
    fn run_thread(&self, id: u32) -> Option<ThreadRun> {
        if self.has_ended() || self.resume.borrow().is_some() {
            return None;
        }
        let mut thread = {
            let mut waiting = self.waiting.borrow_mut();
            let index = waiting.iter().position(|t| t.id == id)?;
            waiting.remove(index)
        };
        let outer_levels = core::mem::replace(&mut *self.levels.borrow_mut(), core::mem::take(&mut thread.levels));
        let outer_tib = self.running.borrow().last().map(|&(_, tib)| tib).unwrap_or(TIB_BASE as u64);
        self.running.borrow_mut().push((id, thread.tib));
        self.set_thread_block(thread.tib);
        let outer_thread = core::mem::replace(&mut crate::sched::current().thread, id);
        let stop = self.execute(&mut thread.regs);
        crate::sched::current().thread = outer_thread;
        self.set_thread_block(outer_tib);
        self.running.borrow_mut().pop();
        let levels = core::mem::replace(&mut *self.levels.borrow_mut(), outer_levels);
        match stop {
            Stop::Suspended => {
                thread.levels = levels;
                self.waiting.borrow_mut().push(thread);
                Some(ThreadRun::Waiting)
            }
            Stop::ThreadExited(code) => Some(ThreadRun::Exited(code)),
            Stop::Ended | Stop::Returned(_) => Some(ThreadRun::Exited(0)),
        }
    }
}

impl NativeMemory<'_> {
    fn regs(&self) -> &UserRegs {
        unsafe { &*self.regs }
    }

    /// Unmap [va, va + size): no longer the program's.
    fn unmap_range(&mut self, va: u64, size: u64) -> bool {
        let (start, end) = (va & !(PAGE - 1), (va + size + PAGE - 1) & !(PAGE - 1));
        {
            let mut unmapped = self.runner.unmapped.borrow_mut();
            if unmapped.len() >= 256 {
                unmapped.pop_front();
            }
            unmapped.push_back((start, end));
        }
        let mut reserved = self.runner.reserved.borrow_mut();
        let mut kept = Vec::new();
        for &(s, e) in reserved.iter() {
            if e <= start || s >= end {
                kept.push((s, e));
                continue;
            }
            if s < start {
                kept.push((s, start));
            }
            if e > end {
                kept.push((end, e));
            }
        }
        *reserved = kept;
        drop(reserved);
        self.runner.space.unmap(start, end - start);
        self.runner.shared_pages.borrow_mut().retain(|&va, pages| va + pages.len() as u64 <= start || va >= end);
        true
    }
}

impl GuestMemory for NativeMemory<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.runner.read(va as u64, len)
    }

    fn protection_changed(&mut self, va: u64, size: u64) {
        self.runner.space.forbid_execute(va, size);
    }

    fn keeps_data_from_running(&mut self) -> Option<bool> {
        Some(self.runner.space.keeps_data_from_running())
    }

    fn set_keep_data_from_running(&mut self, on: bool) -> bool {
        self.runner.space.set_keep_data_from_running(on)
    }

    fn flush_instruction_cache(&mut self, va: u64, size: u64) {
        self.runner.space.flush_instruction_cache(va, size);
    }

    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.runner.write(va as u64, bytes).then_some(())
    }

    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }

    // Read in place (the trait's own read a list on the heap, #394).
    fn read_u32(&mut self, va: u32) -> Option<u32> {
        self.runner.read_u32(va as u64)
    }

    fn read_u64(&mut self, va: u32) -> Option<u64> {
        self.runner.read_u64(va as u64)
    }

    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.runner.read(va, len)
    }

    fn read_bytes_unlocked(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        // The page tables only, as the lockless calls read a stack
        // (`try_lockless_call`): a page not there yet (`touch` brings it
        // in, with the runner's state) is read again with the lock.
        if !memory::range_usable(va as u64, len, 1 << 32, |page| self.runner.space.is_mapped(page)) {
            return None;
        }
        let mut bytes = vec![0u8; len];
        self.runner.space.read(va as u64, &mut bytes).then_some(bytes)
    }

    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.runner.write(va, bytes).then_some(())
    }

    fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
        let va = va as u64;
        if va & 3 != 0 || !self.runner.touch(va, 4) {
            return None;
        }
        let pointer = self.runner.space.translate_for_write(va)? as *mut u32;
        // The program's other threads change it on other CPUs.
        let atomic = unsafe { core::sync::atomic::AtomicU32::from_ptr(pointer) };
        Some(atomic.compare_exchange(current, new, core::sync::atomic::Ordering::SeqCst, core::sync::atomic::Ordering::SeqCst))
    }

    fn ptr_size(&self) -> u32 {
        if self.runner.x64 {
            8
        } else {
            4
        }
    }

    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        // Only where nothing is yet, as on the test runner: VirtualAlloc
        // at an address the program chose must not land on an image or
        // another reservation (the .NET runtime probes near its DLL).
        let start = va as u64 & !(PAGE - 1);
        let end = (va as u64 + size as u64 + PAGE - 1) & !(PAGE - 1);
        let limit = memory::user_end(self.runner.x64, self.runner.large_address_aware);
        let taken = self.runner.reserved.borrow().iter().any(|&(s, e)| start < e && end > s);
        if start == 0 || end > limit || taken {
            return false;
        }
        self.runner.reserve(start, end - start);
        true
    }

    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.unmap_range(va as u64, size as u64)
    }

    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let Some(start) = self.runner.find_free(preferred as u64, size as u64) else {
            log!("[mem] no room for {size:#x} bytes (asked {preferred:#x})");
            return None;
        };
        self.runner.reserve(start, size as u64);
        Some(start as u32)
    }


    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        let size = (size + PAGE - 1) & !(PAGE - 1);
        let Some(section) = memory::SharedMemory::new(size as usize) else {
            log!("[mem] no memory for {size:#x} shared bytes at {va:#x}");
            return false;
        };
        let physical = crate::paging::to_physical(section.pointer(0) as u64);
        let runner = self.runner;
        if !runner.space.map_frames(va, physical, size) {
            return false;
        }
        runner.reserve(va, size);
        let alias = alias.map(|low| low as u64).filter(|&low| runner.space.map_frames(low, physical, size));
        if let Some(low) = alias {
            runner.reserve(low, size);
        }
        runner.shared.borrow_mut().insert(va, (size, alias, section));
        true
    }

    fn unmap_shared(&mut self, va: u64) -> bool {
        let Some((size, alias, _section)) = self.runner.shared.borrow_mut().remove(&va) else { return false };
        self.unmap_range(va, size);
        if let Some(low) = alias {
            self.unmap_range(low, size);
        }
        true
    }

    fn map_section(&mut self, section: alloc::sync::Arc<memory::SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
        let size = (size as u64 + PAGE - 1) & !(PAGE - 1);
        if offset as u64 + size > section.len() as u64 {
            return None;
        }
        let runner = self.runner;
        let va = runner.find_free(if preferred != 0 { preferred as u64 } else { memory::SEPARATE_BASE as u64 }, size)?;
        let physical = crate::paging::to_physical(section.pointer(offset) as u64);
        if !runner.space.map_frames(va, physical, size) {
            return None;
        }
        runner.reserve(va, size);
        runner.shared.borrow_mut().insert(va, (size, None, section));
        Some(va as u32)
    }

    fn unmap_section(&mut self, va: u32) -> bool {
        let Some((size, _, _section)) = self.runner.shared.borrow_mut().remove(&(va as u64)) else { return false };
        self.unmap_range(va as u64, size);
        true
    }

    fn can_share_pages(&self) -> bool {
        true
    }

    fn map_shared_pages(&mut self, va: u32, pages: &alloc::sync::Arc<memory::SharedPages>) -> bool {
        let va = va as u64;
        let runner = self.runner;
        let size = pages.len() as u64;
        // Only into what the caller reserved.
        if va & (PAGE - 1) != 0 || !runner.reserved.borrow().iter().any(|&(s, e)| va >= s && va + size <= e) {
            return false;
        }
        let frames: Vec<u64> = (0..pages.len() / PAGE as usize).map(|i| crate::paging::to_physical(pages.page(i) as u64)).collect();
        if !runner.space.map_copy_on_write(va, &frames) {
            return false;
        }
        runner.shared_pages.borrow_mut().insert(va, pages.clone());
        true
    }

    fn mapped(&mut self) -> Vec<(u64, u64)> {
        // (first, last) addresses, inclusive.
        self.runner.reserved.borrow().iter().map(|&(s, e)| (s, e - 1)).collect()
    }

    fn add_tls(&mut self, template: &[u8]) -> Option<u32> {
        self.runner.add_tls(template)
    }

    fn is_arm64(&self) -> bool {
        Arch::IS_ARM64
    }

    fn xmm(&mut self, index: usize) -> u64 {
        Arch::xmm(self.regs(), index)
    }

    fn set_xmm0(&mut self, bits: u64) {
        let regs = unsafe { &mut *self.regs };
        Arch::set_xmm0(regs, bits);
    }

    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
        self.runner.call(self.regs(), func as u64, &args, None, None).map(|v| v as u32)
    }

    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.runner.call(self.regs(), func as u64, args, None, None)
    }

    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.runner.call(self.regs(), func, args, None, None)
    }

    fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        let (args, vectors) = Arch::float_args(args, floats, self.runner.x64);
        self.runner.call_vector(self.regs(), func, &args, &vectors, None, None)
    }

    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        let args: Vec<u64> = args.iter().map(|&a| a as u64).collect();
        self.runner.call(self.regs(), func as u64, &args, ebp.map(u64::from), ecx.map(u64::from)).map(|v| v as u32)
    }

    fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
        self.runner.create_thread(entry as u64, param as u64, stack_size as u64)
    }

    fn current_thread(&self) -> u32 {
        self.runner.current_thread()
    }

    fn current_tib(&self) -> u32 {
        self.runner.current_tib() as u32
    }

    fn is_worker(&self) -> bool {
        self.runner.is_worker()
    }

    fn others_running(&self) -> bool {
        !self.runner.workers.borrow().is_empty()
    }

    fn waiting_threads(&self) -> Vec<u32> {
        self.runner.waiting.borrow().iter().map(|t| t.id).collect()
    }

    fn threads_beneath(&self) -> Vec<u32> {
        // (A thread on a CPU of its own has nothing beneath it: the
        // nesting is the first CPU's.)
        if self.runner.is_worker() {
            return Vec::new();
        }
        let running = self.runner.running.borrow();
        running.split_last().map(|(_, beneath)| beneath.iter().map(|&(id, _)| id).collect()).unwrap_or_default()
    }

    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.runner.run_thread(id)
    }

    fn suspend_thread(&mut self) -> bool {
        let runner = self.runner;
        if runner.running.borrow().len() < 2 || !runner.levels.borrow().is_empty() || runner.resume.borrow().is_some() {
            return false;
        }
        runner.signal.set(Some(Signal::Suspend));
        true
    }

    fn end_thread(&mut self, code: u32) -> bool {
        let runner = self.runner;
        if (runner.running.borrow().len() < 2 && !runner.is_worker()) || !runner.levels.borrow().is_empty() {
            return false;
        }
        runner.signal.set(Some(Signal::Exit(code)));
        true
    }

    fn registers(&mut self) -> Option<Registers> {
        Some(Arch::to_registers(self.regs()))
    }

    fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
        self.runner.thread_registers(id)
    }

    fn thread_teb(&self, id: u32) -> Option<u64> {
        self.runner.thread_teb(id)
    }

    fn kick_thread(&mut self, _id: u32) {
        // A thread in its own code on another CPU comes back to the
        // kernel (`ending`) and stops there (#642).
        self.runner.kick_workers();
    }

    fn request_resume(&mut self, resume: Resume) {
        *self.runner.resume.borrow_mut() = Some(resume);
    }

    fn request_resume_full(&mut self, registers: FullRegisters) {
        *self.runner.resume.borrow_mut() = Some(Arch::resume_from_full(&registers));
        *self.runner.resume_full.borrow_mut() = Some(registers);
    }

    fn set_full_registers(&mut self, registers: &FullRegisters) {
        let teb = self.runner.current_tib();
        let regs = unsafe { &mut *self.regs };
        Arch::from_full_registers(regs, registers, teb, false);
    }

    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(Arch::to_full_registers(self.regs()))
    }

    fn callback_levels(&self) -> Vec<u32> {
        self.runner.levels.borrow().iter().map(|&l| l as u32).collect()
    }

    fn resume_pending(&self) -> bool {
        self.runner.resume.borrow().is_some()
    }

    fn exception_dispatcher(&self) -> Option<u32> {
        (self.runner.dispatcher != 0).then_some(self.runner.dispatcher as u32)
    }

    fn stopping(&self) -> bool {
        // (TerminateThread on the thread: its call goes no further, #582.)
        self.runner.has_ended() || self.runner.terminated_here().is_some()
    }

    fn terminate_thread(&mut self, id: u32) -> bool {
        let runner = self.runner;
        let waiting = {
            let mut waiting = runner.waiting.borrow_mut();
            waiting.iter().position(|t| t.id == id).map(|index| waiting.remove(index))
        };
        if waiting.is_some() {
            // Off the CPU: its registers go, and its stack and thread
            // block.
            runner.release_thread(id);
            return true;
        }
        // On a CPU of its own, maybe in its own code: taken back to the
        // kernel to look (`ending`).
        runner.kick_workers();
        false
    }

    /// The desktop is there: programs show windows and wait for input.
    fn has_host(&self) -> bool {
        true
    }

    fn pump(&mut self, block: bool) {
        crate::desktop::pump(block);
    }

    /// The desktop runs on its own and wakes a program's message waits
    /// when it gives it input (`kobj::wake(pid, KEY_MESSAGES)`): a wait need not
    /// look again every millisecond, taking the lock back each time.
    fn parks_for_messages(&self) -> bool {
        true
    }
}

/// A thread of a program on a task of its own.
fn worker_main(runner: usize, id: u32, mut regs: Box<UserRegs>, tib: u64) {
    let runner = unsafe { &*(runner as *const Runner) };
    let hold = otw_vm::kernel::lock::Hold::new(&runner.lock);
    // Its time is the process's.
    crate::sched::current().pid = runner.state.borrow().pid;
    crate::sched::current().thread = id;
    runner.set_thread_block(tib);
    // Created suspended: it waits to be resumed (or ended, #582), its
    // registers at its start kept for GetThreadContext and
    // SetThreadContext (#642).
    let suspended = runner.syscalls.thread_suspended(id);
    if suspended {
        otw_vm::kernel::suspend::park(id, Arch::to_full_registers(&regs), false);
    }
    while runner.syscalls.thread_suspended(id) && !runner.has_ended() && otw_vm::kernel::terminate::code_of(id).is_none() {
        otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
    }
    if let Some(full) = suspended.then(|| otw_vm::kernel::suspend::unpark(id)).flatten() {
        Arch::from_full_registers(&mut regs, &full, tib, true);
    }
    if otw_vm::platform::env::var_os("OTW_TRACE_THREADS").is_some() || id <= 6 {
        log!("OTW kernel: thread {id} starts on CPU {}", apic::cpu_index());
    }
    let stop = if runner.has_ended() { Stop::Ended } else { runner.execute(&mut regs) };
    // (Its TerminateThread mark, if any, is done with: #582.)
    otw_vm::kernel::terminate::forget(id);
    if !runner.has_ended() {
        let code = if let Stop::ThreadExited(code) = stop { code } else { 0 };
        let mut memory = NativeMemory { runner, regs: &mut *regs };
        runner.syscalls.thread_exited(&mut memory, id, code);
    }
    runner.levels.forget();
    runner.resume.forget();
    runner.resume_full.forget();
    runner.signal.forget();
    runner.workers.borrow_mut().remove(&crate::sched::current_id());
    Arch::clear_thread_block();
    if !runner.has_ended() {
        runner.release_thread(id);
    }
    // Counted as stopped while it holds the lock: a process that ends as
    // processes do drops its runner once its first thread has the lock
    // again, so nothing of the runner is touched after `drop(hold)`...
    let last = runner.threads.stopped();
    let at = runner as *const Runner as usize;
    drop(hold);
    // ...unless this was the last thread of a process given up (it held
    // the lock when another thread failed outside it): its memory goes
    // now (#364).
    if last {
        let pid = ABANDONED.lock().iter().find(|g| g.runner == at).map(|g| g.pid);
        if let Some(pid) = pid {
            free_gone(pid);
        }
    }
}

/// Each module's static TLS template (its TLS directory's data and zero
/// fill); writes the module's index variable.
fn tls_templates(image: &Image, runner: &Runner) -> Vec<Vec<u8>> {
    let mut templates = Vec::new();
    for module in &image.modules {
        let memory = &module.memory;
        let read32 = |at: usize| memory.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let Some(pe) = read32(0x3C).map(|v| v as usize) else { continue };
        let x64 = module.image.is64;
        let directories = pe + 24 + if x64 { 112 } else { 96 };
        let (Some(rva), Some(size)) = (read32(directories + 9 * 8), read32(directories + 9 * 8 + 4)) else { continue };
        if rva == 0 || size == 0 {
            continue;
        }
        let at = rva as usize;
        let width = if x64 { 8 } else { 4 };
        let field = |index: usize| read32(at + index * width).unwrap_or(0);
        let (start, end, index_va) = (field(0), field(1), field(2));
        let zero_fill = read32(at + 4 * width).unwrap_or(0);
        let base = module.image.image_base;
        let data = memory.get(start.wrapping_sub(base) as usize..end.wrapping_sub(base) as usize).unwrap_or_default();
        // (SizeOfZeroFill is the file's: no template of gigabytes, #348.)
        let template = otw_vm::kernel::sized::tls_template(data, zero_fill);
        runner.write(index_va as u64, &(templates.len() as u32).to_le_bytes());
        templates.push(template);
    }
    templates
}

/// Load the program at `path` (`C:\\…`) from drive C: and run it to the
/// end (a program the desktop starts).
/// `token`: who it runs as, when not the logged-on user unelevated (the
/// user agreed to elevate it).
pub fn run(path: &str, command_line: &str, token: Option<otw_vm::win32::security::Token>) -> Ended {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    if let Some(token) = token {
        shared.borrow_mut().token = token;
    }
    // Every program the desktop starts shares the session's clipboard.
    shared.borrow_mut().clipboard.system = otw_vm::win32::clipboard::session();
    let pid = kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    KernelLauncher::install(&shared);
    // (Handed over: once it runs, its runner holds the state, #370.)
    let (ended, _) = run_process(shared, path, command_line, b"");
    finish_process(pid, path, &ended);
    match ended {
        Ended::Exited(code) if show_crash(pid) => Ended::Crashed(code),
        ended => ended,
    }
}

/// A process ended: if an exception nobody handled ended it, say so on
/// the desktop as Windows Error Reporting does (#28). Whether it did.
fn show_crash(pid: u32) -> bool {
    let Some(crash) = otw_vm::win32::werfault::take(pid) else { return false };
    let (title, text) = otw_vm::win32::werfault::dialog(&crash);
    log!("OTW kernel: process {pid:#x}: {}", text.lines().next().unwrap_or(""));
    // WER's DontShowUI, Disabled or the program's WER_FAULT_REPORTING_NO_UI:
    // the report without the dialog (#487).
    if crash.ui {
        crate::desktop::program_crashed(title, text);
    }
    true
}

/// A process ended: its exit code for those who wait for it, its handles
/// closed.
fn finish_process(pid: u32, path: &str, ended: &Ended) {
    let code = exit_code(path, ended);
    log!("OTW kernel: process {pid:#x} is gone, its memory freed (at {} ms)", apic::now_us() / 1000);
    kobj::with(|k| {
        k.end(pid, code);
        k.close_all(pid);
    });
    otw_vm::win32::console::process_ended(pid);
    kobj::notify();
    crate::sched::current().pid = 0;
    crate::load::forget(pid);
}

/// Locks of processes other than `runner`'s (the running task's, as
/// `sched::calling` names it) that the running task holds (#365: given up,
/// it would keep them for good). Asked by the panic handler only when the
/// task holds no kernel-wide lock.
pub(crate) fn others_locks_held(runner: usize) -> u32 {
    // SAFETY: the task's runner, which lives while the call is served.
    let runner = unsafe { &*(runner as *const Runner) };
    otw_vm::kernel::lock::others_held(alloc::sync::Arc::as_ptr(&runner.lock))
}

/// End only the program whose call the running task serves: the call
/// cannot go on (`cause`: a block it needed could not be had, or OTW's
/// code serving it panicked, `panic`: `contain::panic_text`), and the
/// panic handler decided so (`otw_vm::kernel::contain`). The task is given up for good, with
/// everything on its stack (the process's lock, its state, borrowed:
/// never looked at again); the rest of the system lets the process go by
/// its process id alone. Never returns.
///
/// `runner` and `call`: the task's (`sched::calling`), which live while the
/// call is served, and stay (nothing below this task is dropped).
pub(crate) fn contain(runner: usize, call: usize, cause: otw_vm::kernel::contain::Cause, panic: &str) -> ! {
    let task = crate::sched::current();
    task.containing = true;
    let pid = task.pid;
    // SAFETY: see above.
    let runner_at = runner;
    let runner = unsafe { &*(runner as *const Runner) };
    let call = unsafe { &*(call as *const IatEntry) };
    let why = otw_vm::kernel::contain::reason(cause, &otw_vm::kernel::iat::call_name(call), panic);
    match cause {
        otw_vm::kernel::contain::Cause::Panic => log!("OTW kernel: BUG: {} (process {pid:#x}) is ended: {why}", runner.name),
        otw_vm::kernel::contain::Cause::NoMemory { .. } => log!("OTW kernel: {} (process {pid:#x}) is ended: {why}", runner.name),
    }
    pin(runner_at, pid);
    let_go(runner_at, pid, cause.exit_code(), Some(&why));
    stop_thread(pid)
}

/// Give process `pid` up (`contain`, `watch_ending`), its runner at
/// `runner_at`: its lock is abandoned, so its threads stop where they
/// next come for it (in the kernel already, or back from program code:
/// woken on their CPUs), and those running OTW's code where the timer
/// finds them holding nothing others need (#572); the desktop and status
/// reports, looking, get nothing. Its runner stays until the last of its
/// threads has stopped (`free_gone`). Done by the watch with the list of
/// runners held, so that a process ending meanwhile cannot drop its
/// runner unseen (`run_process` looks under the same lock).
fn pin(runner_at: usize, pid: u32) {
    // SAFETY: the caller's (a runner listed, or the running task's).
    let runner = unsafe { &*(runner_at as *const Runner) };
    runner.ended_flag.store(true, core::sync::atomic::Ordering::Release);
    // (Listed first: a thread that finds the lock abandoned looks here.)
    ABANDONED.lock().push(Gone { pid, runner: runner_at, stopped: Vec::new() });
    GIVEN_UP.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
    if !STOPPING.add(pid, runner_at) {
        log!("OTW kernel: process {pid:#x}'s threads stop only where they come for its lock: {} processes stop already", otw_vm::kernel::contain::STOPPING_SLOTS);
    }
    runner.lock.abandon();
    let me = apic::cpu_index();
    for index in (0..apic::cpu_count()).filter(|&i| i != me) {
        apic::wake_cpu(index);
    }
}

/// The rest of giving process `pid` up (after `pin`): the rest of the
/// system lets it go by its process id alone, with exit code `code`
/// (`why`: for the desktop's notice, if there is one).
fn let_go(runner_at: usize, pid: u32, code: u32, why: Option<&str>) {
    // SAFETY: pinned: the runner lives until its threads have stopped.
    let runner = unsafe { &*(runner_at as *const Runner) };
    RUNNERS.lock().unwrap().retain(|&r| r != runner_at);
    crate::desktop::program_gone(&runner.lock, &runner.name, why);
    otw_vm::win32::spawn::ended_pid(pid, code, None);
    crate::load::forget(pid);
    // Its threads asleep come back, to stop at the lock (#364).
    crate::sched::wake_process(pid);
    // Its memory goes once the last of its threads has stopped (#364):
    // until then they may run in it.
    if runner.threads.give_up() {
        free_gone(pid);
    }
}

/// The processes given up whose threads stop where the timer finds them
/// in OTW's code (#572).
static STOPPING: otw_vm::kernel::contain::Stopping = otw_vm::kernel::contain::Stopping::new();

/// From an interrupt that came while the running task ran the kernel's
/// own code, with the stack pointer `sp` and interrupts on or not there:
/// whether the task stops instead of going on (#572), a thread of a
/// process given up looping inside one of OTW's calls that never waits
/// nor looks whether its process ends. The interrupt then returns into
/// [`stop_interrupted`], and the task is marked as giving its process up
/// (`Task::containing`). Looks at nothing that takes a lock.
pub(crate) fn stops_where_interrupted(sp: u64, interrupts_on: bool) -> bool {
    if !STOPPING.any() {
        return false;
    }
    let Some((pid, locks_held, containing, on_own_stack)) = crate::sched::interrupted(sp) else { return false };
    let interrupted = otw_vm::kernel::contain::Interrupted {
        pid,
        stopping: STOPPING.runner_of(pid).is_some(),
        on_own_stack,
        locks_held,
        heap_busy: crate::heap_busy(),
        interrupts_on,
        containing,
    };
    let stops = otw_vm::kernel::contain::stops_where_interrupted(&interrupted);
    if stops {
        // On its way to the stop: never stopped again there (the next
        // tick would find it in `stop_interrupted` and start it anew).
        crate::sched::current().containing = true;
    }
    stops
}

/// Where a task the timer stopped in OTW's code goes
/// ([`stops_where_interrupted`]): on its own stack below the frames of
/// the code it was running, which never runs on (nothing of it is
/// dropped: what it held was its process's alone, as for `contain`).
pub(crate) extern "C" fn stop_interrupted() -> ! {
    let task = crate::sched::current();
    let pid = task.pid;
    let call = if task.call == 0 { String::from("OTW's code") } else { otw_vm::kernel::iat::call_name(unsafe { &*(task.call as *const IatEntry) }) };
    // (A task of a program holds only its own process's lock on bare
    // metal: programs started by a call run as tasks of their own.)
    if let Some(runner) = STOPPING.runner_of(pid) {
        let others = others_locks_held(runner);
        if others != 0 {
            log!("OTW kernel: BUG: a thread of process {pid:#x} stopped holding {others} other processes' locks");
        }
    }
    log!("OTW kernel: a thread of process {pid:#x} (task {}) stops in {call}: the process was ended", task.id);
    stop_thread(pid)
}

/// Every so often, a look at the processes that end (another process or
/// End task ended them, their user logged off, or they exit) but still
/// keep their lock busy after [`otw_vm::kernel::contain::ENDING_GRACE_US`]
/// (#572): a thread looping inside one of OTW's calls that never waits
/// nor looks whether its process ends (`sync::ending`) never comes back
/// for its lock, and the process never went (its CPU, its memory, its
/// entry in Task Manager). Such a process is given up as `contain` gives
/// one up, and the looping thread stops where the timer next finds it.
pub fn start_watch() {
    crate::sched::spawn(|| {
        // Ended from outside, and exiting of themselves.
        let mut ended = otw_vm::kernel::contain::Ending::new(otw_vm::kernel::contain::ENDING_GRACE_US);
        let mut exiting = otw_vm::kernel::contain::Ending::new(otw_vm::kernel::contain::EXITING_GRACE_US);
        // Whose lock a thread TerminateThread ended keeps in a call (#582):
        // a call may hold it a while as it ends, so only far longer counts.
        let mut stuck = otw_vm::kernel::contain::Ending::new(otw_vm::kernel::contain::EXITING_GRACE_US);
        loop {
            crate::sched::sleep_us(50_000);
            watch_ending(&mut ended, &mut exiting, &mut stuck);
        }
    });
}

fn watch_ending(ended: &mut otw_vm::kernel::contain::Ending, exiting: &mut otw_vm::kernel::contain::Ending, stuck: &mut otw_vm::kernel::contain::Ending) {
    // Seen without their locks (the process table looked at with the list
    // of runners given back): whether each exits (or a thread of it asked
    // to, #583), and the code TerminateThread gave the thread that holds
    // its lock, if it did (#582).
    let listed: Vec<(u32, bool, Option<u32>)> = {
        let runners = RUNNERS.lock().unwrap();
        runners
            .iter()
            .map(|&r| unsafe { &*(r as *const Runner) })
            .filter(|r| r.pid != 0 && !r.lock.abandoned())
            .map(|r| {
                let flagged = r.ended_flag.load(core::sync::atomic::Ordering::Acquire) || r.exit_asked.load(core::sync::atomic::Ordering::Acquire);
                (r.pid, flagged, holder_terminated(r))
            })
            .collect()
    };
    let (mut seen_ended, mut seen_exiting, mut seen_stuck) = (Vec::new(), Vec::new(), Vec::new());
    for (pid, flagged, terminated) in listed {
        if kobj::terminated(pid) {
            seen_ended.push(pid);
        } else if flagged {
            seen_exiting.push(pid);
        } else if terminated.is_some() {
            seen_stuck.push(pid);
        }
    }
    let now = apic::now_us();
    let mut overdue = ended.overdue(now, &seen_ended);
    overdue.extend(exiting.overdue(now, &seen_exiting));
    overdue.extend(stuck.overdue(now, &seen_stuck));
    for pid in overdue {
        let runners = RUNNERS.lock().unwrap();
        let Some(&runner_at) = runners.iter().find(|&&r| unsafe { &*(r as *const Runner) }.pid == pid) else { continue };
        let runner = unsafe { &*(runner_at as *const Runner) };
        let holder = match otw_vm::kernel::lock::Hold::look_within(&runner.lock, core::time::Duration::from_millis(50)) {
            // It gives its lock up: it ends the usual way.
            otw_vm::kernel::lock::Seen::Got(_) | otw_vm::kernel::lock::Seen::Gone => {
                ended.forget(pid);
                exiting.forget(pid);
                stuck.forget(pid);
                continue;
            }
            otw_vm::kernel::lock::Seen::Busy => runner.lock.holder(),
        };
        let call = holder.and_then(|h| crate::sched::describe(h.as_u64())).filter(|d| d.call != 0).map(|d| otw_vm::kernel::iat::call_name(unsafe { &*(d.call as *const IatEntry) }));
        let terminated = kobj::terminated(pid);
        let exits = runner.ended_flag.load(core::sync::atomic::Ordering::Acquire) || runner.exit_asked.load(core::sync::atomic::Ordering::Acquire);
        // A thread TerminateThread ended that keeps its process's lock in
        // a call for good (#582): the process, whose state the call has
        // in hand, cannot go on without it; it ends with the thread's code.
        let thread_code = (!terminated && !exits).then(|| holder_terminated(runner)).flatten();
        let code = kobj::exit_code(pid).or(thread_code).unwrap_or(runner.exit.load(core::sync::atomic::Ordering::Acquire));
        let how = if terminated {
            "it was ended"
        } else if thread_code.is_some() {
            "a thread of it was ended (TerminateThread)"
        } else {
            "it exits"
        };
        let why = alloc::format!("{how}, but kept its lock in {} for good", call.as_deref().unwrap_or("OTW's code"));
        let since = ended.since(pid).or_else(|| exiting.since(pid)).map_or(0, |since| apic::now_us().saturating_sub(since) / 1000);
        log!("OTW kernel: {} (process {pid:#x}) is given up {since} ms after it began to end: {why} (its lock is {})", runner.name, runner.lock.holder_said());
        pin(runner_at, pid);
        drop(runners);
        // Ended by the user or another program: it ends as asked, with no
        // notice. Exiting of itself, it did not end as it should have.
        let_go(runner_at, pid, code, (!terminated).then_some(why.as_str()));
        ended.forget(pid);
        exiting.forget(pid);
        stuck.forget(pid);
    }
}

/// The exit code TerminateThread gave the thread whose task holds
/// `runner`'s lock, if it did (#582): a thread ended that way but still
/// in a call. Looked at without the lock.
fn holder_terminated(runner: &Runner) -> Option<u32> {
    if !otw_vm::kernel::terminate::any() {
        return None;
    }
    let holder = runner.lock.holder()?;
    let thread = crate::sched::describe(holder.as_u64())?.thread;
    (thread != 0).then(|| otw_vm::kernel::terminate::code_of(thread)).flatten()
}

/// A process given up (`contain`): its threads that have stopped so far,
/// and its runner (on its first thread's stack; 0 once its memory went).
struct Gone {
    pid: u32,
    runner: usize,
    /// The tasks given up so far (their stacks go with its memory).
    stopped: Vec<u64>,
}

/// The processes given up (`contain`): a task of one of them that finds
/// its lock abandoned is given up too.
static ABANDONED: crate::sync::SpinLock<Vec<Gone>> = crate::sync::SpinLock::new(Vec::new());
/// How many processes were given up (`ABANDONED`'s length, never less):
/// while none was, a wait's end looks no further (`after_wait`).
static GIVEN_UP: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The running task is back from a wait (a `Condvar`'s, the library's
/// locks of the wait given back): a thread of a process given up stops
/// here for good (#371). Woken when its process was given up
/// (`sched::wake_process`), a thread in a wait with no time limit would
/// otherwise wait again for what only the given-up thread would have
/// done, never reaching its process's lock to stop there; the process's
/// memory would never go (`contain::Threads`).
pub(crate) fn after_wait() {
    if GIVEN_UP.load(core::sync::atomic::Ordering::SeqCst) == 0 {
        return;
    }
    let (pid, locks_held, containing, id) = match crate::sched::stopped_task() {
        Some((_, _, pid, locks, containing)) if pid != 0 => (pid, locks, containing, crate::sched::current_id()),
        _ => return,
    };
    let given_up = ABANDONED.lock().iter().any(|g| g.pid == pid);
    let woken = otw_vm::kernel::contain::Woken { pid, given_up, locks_held, interrupts_on: crate::arch::interrupts_enabled(), containing };
    if otw_vm::kernel::contain::stops_after_wake(&woken) {
        log!("OTW kernel: a thread of process {pid:#x} (task {id}) stops after its wait: the process was ended");
        stop_thread(pid);
    }
}

/// The running task, a thread of process `pid` that was given up, stops
/// for good (#349); the last of its threads to stop frees the process's
/// memory (#364).
fn stop_thread(pid: u32) -> ! {
    let task = crate::sched::current();
    // Off the program's tables before it counts as stopped: once the last
    // has, no CPU has them.
    Arch::clear_thread_block();
    let id = task.id;
    task.pid = 0;
    task.call = 0;
    task.runner = 0;
    // (TerminateThread's mark on its thread, if any, goes with it: #582.)
    otw_vm::kernel::terminate::forget(core::mem::take(&mut task.thread));
    let runner = {
        let mut gone = ABANDONED.lock();
        let Some(gone) = gone.iter_mut().find(|g| g.pid == pid) else { crate::fatal("a thread of a process given up that was never given up") };
        gone.stopped.push(id);
        gone.runner
    };
    // SAFETY: the runner lives (on its first thread's stack) until the
    // last thread has stopped: this one has not yet.
    if runner != 0 && unsafe { &*(runner as *const Runner) }.threads.stopped() {
        free_gone(pid);
    }
    crate::sched::abandon()
}

/// Every thread of process `pid`, given up, has stopped (#364): its
/// address space goes, its sections, its runner with everything it holds
/// (#370: the loaded program, the per-thread maps, its Win32 state), and
/// (once each is switched away from) its given-up tasks with their stacks.
/// What the rest of the system kept of it went when it was given up
/// (`spawn::ended_pid`): what is freed here was the process's alone.
fn free_gone(pid: u32) {
    STOPPING.remove(pid);
    let (runner, tasks) = {
        let mut gone = ABANDONED.lock();
        let Some(gone) = gone.iter_mut().find(|g| g.pid == pid) else { return };
        (core::mem::replace(&mut gone.runner, 0), core::mem::take(&mut gone.stopped))
    };
    if runner == 0 {
        return;
    }
    let runner_at = runner;
    // SAFETY: as in `stop_thread`; no thread of the process runs, and none
    // was left on its tables.
    let runner = unsafe { &*(runner as *const Runner) };
    let frames = unsafe { runner.space.release() };
    // The sections it mapped (shared with others: those keep theirs);
    // one borrowed on a given-up stack stays.
    let mut sections = 0;
    if let Ok(mut shared) = runner.shared.try_borrow_mut() {
        sections += shared.len();
        shared.clear();
    }
    if let Ok(mut shared) = runner.shared_pages.try_borrow_mut() {
        sections += shared.len();
        shared.clear();
    }
    log!(
        "OTW kernel: process {pid:#x}'s memory is freed: {} KiB of pages and tables, {sections} sections; {} given-up threads (heap: {} KiB free)",
        frames * 4,
        tasks.len(),
        crate::memory().1 >> 10
    );
    // The runner lives on its first thread's stack, which is never
    // unwound (#370): it is dropped in its place, as unwinding would
    // have, and nothing looks at it again (it left `RUNNERS`, the
    // desktop and this list when the process was given up; its threads
    // have stopped). Its space, emptied above, gives back its root.
    let state = Rc::downgrade(&runner.state);
    let before = crate::memory().1;
    // SAFETY: see above; `runner` is not used after this.
    unsafe { core::ptr::drop_in_place(runner_at as *mut Runner) };
    // A handle to the state still held on a stopped thread's stack (a
    // call in the middle of a service keeps one) would keep it: emptied.
    // SAFETY: every thread of the process has stopped.
    let left = unsafe { otw_vm::win32::spawn::free_left(&state) };
    log!(
        "OTW kernel: process {pid:#x}'s runner and Win32 state are freed ({left:?}): {} KiB (heap: {} KiB free)",
        crate::memory().1.saturating_sub(before) >> 10,
        crate::memory().1 >> 10
    );
    crate::sched::free_when_stopped(&tasks);
}

/// A thread found its process's lock abandoned (`BigLock::abandon`): one
/// of the process's goes no further. Anything else (the desktop, another
/// program) must never wait for a lock that can be abandoned: the kernel
/// stops, saying so.
pub(crate) fn on_abandoned_lock() {
    let task = crate::sched::current();
    let pid = task.pid;
    if pid != 0 && ABANDONED.lock().iter().any(|g| g.pid == pid) {
        log!("OTW kernel: a thread of process {pid:#x} (task {}) stops: the process was ended", task.id);
        stop_thread(pid);
    }
    crate::fatal(&format!("task {} (process {pid:#x}) waited for the lock of a process that was ended", task.id))
}

/// The exit code of a process that ended so; for one that could not start
/// because a DLL it needs is missing, the message Windows shows.
fn exit_code(path: &str, ended: &Ended) -> u32 {
    match ended {
        Ended::Exited(code) | Ended::Terminated(code) | Ended::Crashed(code) => *code,
        Ended::Failed(_) => 0xC000_0005,
        Ended::Missing(missing) => {
            let program = path.rsplit('\\').next().unwrap_or(path);
            log!("OTW kernel: {program}: {missing}");
            crate::desktop::notify(missing.caption(program), missing.text());
            missing.status()
        }
    }
}

/// Starts the programs a program creates (`CreateProcess`), as on Linux
/// (`vm::NestedLauncher`): each runs alongside its parent, as a task of
/// its own (on the CPU the scheduler gives it), and the call returns at
/// once (see `otw_vm::win32::spawn`).
struct KernelLauncher;

impl KernelLauncher {
    fn install(shared: &Rc<RefCell<SharedState>>) {
        shared.borrow_mut().launcher = otw_vm::win32::LauncherSlot(Some(Rc::new(KernelLauncher)));
    }
}

impl otw_vm::win32::Launcher for KernelLauncher {
    fn start(&self, parent: &otw_vm::win32::ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: otw_vm::win32::LaunchOptions) -> Result<u32, String> {
        use otw_vm::win32::spawn;
        if options.detached {
            // As if started from the desktop.
            let path = String::from_utf8_lossy(path).into_owned();
            let name = String::from(path.rsplit('\\').next().unwrap_or(&path));
            let token = parent.shared.borrow_mut().pending_token.take();
            // Its arguments: the command line after the program.
            let line = String::from_utf8_lossy(command_line).into_owned();
            let line = line.trim_start();
            let arguments = match line.strip_prefix('"') {
                Some(quoted) => quoted.find('"').map_or("", |end| &quoted[end + 1..]),
                None => line.find(' ').map_or("", |end| &line[end..]),
            };
            crate::desktop::launch_with(&path, &name, arguments.trim_start(), token);
            return Ok(0);
        }
        let child64 = spawn::child_is64(path, &options)?;
        let helper = spawn::is_helper(parent, child64, &options);
        let parent_pid = parent.shared.borrow().pid;
        let mut child = spawn::prepare(parent, path, command_line, directory, options, helper);
        let pid = child.pid;
        log!("OTW kernel: process {pid:#x} starts alongside {parent_pid:#x}: {}", String::from_utf8_lossy(command_line));
        crate::sched::spawn(move || {
            let shared = child.state();
            KernelLauncher::install(&shared);
            // Created suspended: it waits to be resumed once loaded
            // (`SystemCalls::starting`, in run_process).
            let path = String::from_utf8_lossy(&child.path).into_owned();
            let command_line = String::from_utf8_lossy(&child.command_line).into_owned();
            let (ended, shared) = run_process(shared, &path, &command_line, &child.directory);
            if let Ended::Failed(why) = &ended {
                log!("OTW kernel: process {pid:#x} failed: {why}");
            }
            log!("OTW kernel: process {pid:#x} is gone, its memory freed (at {} ms)", apic::now_us() / 1000);
            show_crash(pid);
            spawn::ended(&shared, exit_code(&path, &ended));
            crate::sched::current().pid = 0;
            crate::load::forget(pid);
        });
        Ok(pid)
    }
}

/// Load the program at `path` into a process whose Win32 state is
/// `shared`, and run it to the end; the state comes back with how it
/// ended.
///
/// Once the process runs, its runner holds every handle to its state the
/// first thread keeps (the state itself, the loaded image with its own),
/// and nothing else on this stack does: a process given up in the middle
/// of a call never unwinds this stack, and the thread that frees it drops
/// the runner in its place (`free_gone`, #370).
fn run_process(shared: Rc<RefCell<SharedState>>, path: &str, command_line: &str, directory: &[u8]) -> (Ended, Rc<RefCell<SharedState>>) {
    let started = apic::now_us();
    // The task's time is the process's from here.
    crate::sched::current().pid = shared.borrow().pid;
    // Its threads get tasks of their own (and so other CPUs), or take
    // turns; the program is told of as many processors (#468).
    // (32-bit processes' too, #373.)
    let parallel = crate::thread_tasks::own_tasks(true, apic::cpu_count(), otw_vm::platform::env::var("OTW_PARALLEL_THREADS").ok().as_deref());
    let processors = crate::thread_tasks::processors(parallel, apic::cpu_count());
    shared.borrow_mut().processors = processors;
    // The registry's NUMBER_OF_PROCESSORS says the same (#435).
    otw_vm::win32::set_machine_processors(processors);
    let vm = match Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared.clone()) {
        Ok(vm) => vm,
        Err(otw_vm::vm::StartError::Missing(missing)) => return (Ended::Missing(missing), shared),
        Err(error) => return (Ended::Failed(format!("cannot load {path}: {error}")), shared),
    };
    if !directory.is_empty() {
        shared.borrow_mut().current_dir = directory.to_vec();
    }
    let image = vm.process_image();
    let main = image.main();
    if let Err(why) = Arch::supports_image(main) {
        return (Ended::Failed(String::from(why)), shared);
    }
    let x64 = main.is64;
    let (address_waiters, vectored_handlers, heap) = {
        let state = shared.borrow();
        (state.sync.address_waiters.clone(), state.nt.vectored_count.clone(), state.heap.same())
    };
    let pid = shared.borrow().pid;
    let runner = Runner {
        state: shared,
        space: AddressSpace::new(),
        x64,
        large_address_aware: !x64 && main.large_address_aware(),
        entries: vm.iat().entries.clone(),
        lockless: vm.iat().entries.iter().map(|_| core::sync::atomic::AtomicU8::new(otw_vm::win32::lockless::UNKNOWN)).collect(),
        address_waiters,
        vectored_handlers,
        heap,
        name: path.rsplit('\\').next().unwrap_or(path).into(),
        tags: RefCell::new(alloc::vec![0; vm.iat().entries.len()]),
        syscalls: Rc::new(vm.api_context().clone()),
        modules: vm.api_context().modules.clone(),
        dispatcher: image.entry_point(KERNEL_DLL, EXCEPTION_DISPATCHER).unwrap_or(0) as u64,
        thread_return: image.entry_point(KERNEL_DLL, THREAD_RETURN).unwrap_or(0) as u64,
        reserved: RefCell::new(Vec::new()),
        ended: RefCell::new(None),
        ended_flag: core::sync::atomic::AtomicBool::new(false),
        exit: core::sync::atomic::AtomicU32::new(0),
        exit_asked: core::sync::atomic::AtomicBool::new(false),
        pid,
        api_calls: Cell::new(0),
        counts: RefCell::new(alloc::collections::BTreeMap::new()),
        times: RefCell::new(alloc::collections::BTreeMap::new()),
        last_call: PerTask::new(),
        last_rsp: PerTask::new(),
        trace_status: otw_vm::platform::env::var("OTW_TRACE_STATUS").is_ok_and(|v| v != "0"),
        no_memory: otw_vm::platform::env::var("OTW_TEST_NO_MEMORY").ok().filter(|v| !v.is_empty()),
        panic_in: otw_vm::platform::env::var("OTW_TEST_PANIC").ok().filter(|v| !v.is_empty()),
        spin_in: otw_vm::platform::env::var("OTW_TEST_SPIN").ok().filter(|v| !v.is_empty()),
        threads: otw_vm::kernel::contain::Threads::new(),
        resume: PerTask::new(),
        resume_full: PerTask::new(),
        levels: PerTask::new(),
        running: RefCell::new(Vec::new()),
        waiting: RefCell::new(Vec::new()),
        next_thread: Cell::new(2),
        first_thread: Cell::new(1),
        signal: PerTask::new(),
        lock: otw_vm::kernel::lock::BigLock::new(),
        parallel,
        workers: RefCell::new(alloc::collections::BTreeMap::new()),
        in_call: RefCell::new(Vec::new()),
        tls: RefCell::new(Vec::new()),
        recent: RefCell::new(alloc::collections::VecDeque::new()),
        unmapped: RefCell::new(alloc::collections::VecDeque::new()),
        shared: RefCell::new(alloc::collections::BTreeMap::new()),
        shared_pages: RefCell::new(alloc::collections::BTreeMap::new()),
        code: Cell::new((0, 0)),
        data: RefCell::new(Vec::new()),
        thread_ranges: RefCell::new(alloc::collections::BTreeMap::new()),
        vm,
    };
    let image = runner.vm.process_image();
    let main = image.main();
    // The first thread's id, system-wide (#86).
    runner.first_thread.set(runner.syscalls.first_thread_id());
    // Data must not run as code (DEP), as Windows decides by default.
    let dep = otw_vm::platform::env::var("OTW_DEP").unwrap_or_default();
    if otw_vm::kernel::pe::dep_for(&dep, x64, main.dll_characteristics()) && runner.space.keep_data_from_running() {
        log!("OTW kernel: {}", otw_vm::kernel::pe::dep_notice(path));
    }

    // The modules, where the loader placed them.
    for module in &image.modules {
        let base = module.image.image_base as u64;
        if let Some(high) = module.image.high_base() {
            // Linked without relocations above 4 GiB (#129): the same
            // frames at its preferred base, where it runs, and at that base
            // cut to 32 bits, where the subsystem (32-bit addresses) finds
            // it.
            let size = (module.memory.len() as u64 + PAGE - 1) & !(PAGE - 1);
            let Some(section) = memory::SharedMemory::new(size as usize) else {
                return (Ended::Failed(format!("no memory for {path}")), runner.state.clone());
            };
            // SAFETY: the new memory is `size` bytes, at least the image's.
            unsafe { core::ptr::copy_nonoverlapping(module.memory.as_ptr(), section.pointer(0), module.memory.len()) };
            let physical = crate::paging::to_physical(section.pointer(0) as u64);
            if !runner.space.map_frames(base, physical, size) || !runner.space.map_frames(high, physical, size) {
                return (Ended::Failed(format!("cannot map {path} at {high:#x}")), runner.state.clone());
            }
            runner.reserve(base, size);
            runner.reserve(high, size);
            runner.shared.borrow_mut().insert(high, (size, Some(base), section));
            continue;
        }
        runner.reserve(base, module.memory.len() as u64);
        if !runner.write(base, &module.memory) {
            return (Ended::Failed(format!("cannot map {path}")), runner.state.clone());
        }
    }
    Arch::write_thunks_and_sentinel(&runner);
    // Stack, heap, and (64-bit) the larger heap and NTDLL's headers.
    let stack_low = if x64 { X64_STACK_LOW } else { STACK_BASE as u64 };
    runner.reserve(stack_low, (STACK_BASE + STACK_SIZE) as u64 - stack_low);
    runner.data.borrow_mut().push((stack_low, (STACK_BASE + STACK_SIZE) as u64));
    runner.reserve(memory::HEAP_BASE as u64, memory::HEAP_SIZE as u64);
    if x64 {
        runner.reserve(memory::HEAP64_EXTRA_BASE as u64, memory::HEAP64_EXTRA_SIZE as u64);
        for (base, size, headers) in memory::system_images64_for(main.machine) {
            runner.reserve(base as u64, size as u64);
            runner.write(base as u64, &headers);
        }
    } else {
        // A 32-bit process's NTDLL, KERNEL32 and KERNELBASE: headers at
        // their handles.
        for (base, size, headers) in memory::system_images32_for(main.large_address_aware()) {
            runner.reserve(base as u64, size as u64);
            runner.write(base as u64, &headers);
        }
    }
    // KUSER_SHARED_DATA, with the Windows version the program is told.
    {
        let version = otw_vm::win32::unicode::os_version(runner.vm.api_context());
        runner.reserve(memory::SHARED_USER_DATA as u64, PAGE);
        let machine = if cfg!(target_arch = "aarch64") { otw_vm::kernel::pe::IMAGE_FILE_MACHINE_ARM64 } else { otw_vm::kernel::pe::IMAGE_FILE_MACHINE_AMD64 };
        runner.write(memory::SHARED_USER_DATA as u64, &memory::shared_user_data_for(machine, version.major, version.minor, version.build));
    }
    // The first thread's information block and its TLS.
    let tib = TIB_BASE as u64;
    runner.reserve(tib, if x64 { TEB64_SIZE } else { TIB_SIZE });
    if x64 {
        runner.init_teb64(tib, STACK_TOP as u64, X64_STACK_LOW, runner.first_thread.get());
        let peb = tib + 0x2000;
        runner.write(peb + 0x20, &(peb + 0x400).to_le_bytes());
        Arch::init_peb64(&runner, peb);
    } else {
        // The PEB in the TIB's page, its ProcessParameters an all-zero
        // RTL_USER_PROCESS_PARAMETERS after it (the UCRT reads its flags as
        // a program ends).
        for (offset, value) in [(0u64, u32::MAX), (4, layout::STACK_END), (8, STACK_BASE), (0x18, TIB_BASE), (0x30, TIB_BASE + 0x800), (0x810, TIB_BASE + 0xC00)] {
            runner.write(tib + offset, &value.to_le_bytes());
        }
        // NT's ClientId for a program told it runs on NT (#112).
        let nt = otw_vm::win32::unicode::os_version(runner.vm.api_context()).major >= 5;
        for (offset, value) in layout::tib32_client_id(nt, runner.syscalls.process_id(), runner.first_thread.get()).into_iter().flatten() {
            runner.write(tib + offset as u64, &value.to_le_bytes());
        }
    }
    *runner.tls.borrow_mut() = tls_templates(image, &runner);
    runner.install_tls(tib);

    // The entry point, returning to the thread's end.
    let entry = main.start_va();
    let top = (STACK_TOP as u64) & !0xF;
    let mut regs = Box::new(Arch::init_thread_regs(&runner, x64, tib, top, entry, None, runner.thread_return));
    log!(
        "OTW kernel: running {path} ({}-bit, {} modules, {} imports) after {} ms of loading",
        if x64 { 64 } else { 32 },
        image.modules.len(),
        runner.entries.len(),
        (apic::now_us() - started) / 1000
    );

    fn state_in_use(state: usize) -> bool {
        unsafe { &*(state as *const RefCell<SharedState>) }.try_borrow_mut().is_err()
    }
    runner.lock.set_in_use_check(state_in_use, Rc::as_ptr(&runner.state) as usize);
    // A thread giving the lock up in the middle of a call (a wait, a
    // callback) gets its own last error and thread id back with it (#103).
    otw_vm::win32::slow::keep_call_state(&runner.lock, Rc::as_ptr(&runner.state));
    RUNNERS.lock().unwrap().push(&runner as *const Runner as usize);
    let on_desktop = crate::desktop::program_started(&runner.state, &runner.lock, path.rsplit('\\').next().unwrap_or(path));
    // In the subsystem (until program code runs).
    let hold = otw_vm::kernel::lock::Hold::new(&runner.lock);
    // Its memory, its thread block.
    runner.space.activate();
    runner.running.borrow_mut().push((runner.first_thread.get(), tib));
    runner.set_thread_block(tib);
    crate::sched::current().thread = runner.first_thread.get();
    let thread_start = {
        // Created suspended: it waits here, loaded, to be resumed.
        let mut memory = NativeMemory { runner: &runner, regs: &mut *regs as *mut UserRegs };
        if let Some(code) = runner.syscalls.starting(&mut memory) {
            // Ended before it ran (its creator gave up on it).
            runner.end(Ended::Terminated(code));
        }
        runner.syscalls.thread_start(&mut memory)
    };
    if let Some(thunk) = thread_start {
        // As on Windows, the first thread starts in
        // kernel32!BaseThreadInitThunk(TRUE, entry point, PEB) (#115).
        let peb = if x64 {
            runner.read(tib + 0x60, 8).map(|b| u64::from_le_bytes(b[..8].try_into().unwrap_or_default()))
        } else {
            runner.read(tib + 0x30, 4).map(|b| u32::from_le_bytes(b[..4].try_into().unwrap_or_default()) as u64)
        };
        let mut full = Arch::to_full_registers(&regs);
        if Arch::IS_ARM64 {
            // X0, X1, X2; LR stays the thread-end thunk (#140).
            let first = otw_vm::kernel::syscall::first_thread_arm64(top, entry, peb.unwrap_or(0));
            full.arm64_pc = thunk;
            full.arm64_sp = first.sp;
            full.arm64_x[..3].copy_from_slice(&first.registers);
            full.arm64_x[29] = 0;
            full.arm64_x[30] = runner.thread_return;
        } else {
            let first = otw_vm::kernel::syscall::first_thread(x64, top, runner.thread_return, entry, peb.unwrap_or(0));
            for (va, bytes) in &first.stack {
                runner.write(*va, bytes);
            }
            let [rcx, rdx, r8] = first.registers;
            full.rip = thunk;
            full.gpr[4] = first.sp;
            full.gpr[1] = rcx;
            full.gpr[2] = rdx;
            full.gpr[8] = r8;
        }
        Arch::from_full_registers(&mut regs, &full, tib, true);
    }
    let ran = apic::now_us();
    // The program's own DLLs initialise first: DllMain(module,
    // DLL_PROCESS_ATTACH, 0). Win95's system DLLs' entry points are the
    // loader's private hooks, not DllMains: skipped.
    const SYSTEM_DLLS: &[&str] = &["kernel32.dll", "user32.dll", "gdi32.dll", "advapi32.dll", "comctl32.dll", "shell32.dll", "comdlg32.dll"];
    let caller = Arch::dll_init_caller(x64, tib, (STACK_TOP as u64 - 0x100) & !0xF);
    for module in otw_vm::kernel::loader::init_order(&image.modules).into_iter().map(|index| &image.modules[index]) {
        if module.image.entry_rva == 0 || runner.has_ended() || SYSTEM_DLLS.iter().any(|n| module.name.eq_ignore_ascii_case(n)) {
            continue;
        }
        let base = module.image.image_base as u64;
        let result = runner.call(&caller, module.image.entry_va() as u64, &[base, 1, 0], None, None);
        if runner.has_ended() {
            break;
        }
        if result.is_some_and(|r| r as u32 == 0) {
            log!("OTW kernel: {}'s DllMain reported failure", module.name);
        }
    }
    let stop = runner.execute(&mut regs);
    if let Stop::Returned(_) | Stop::Suspended | Stop::ThreadExited(_) = stop {
        runner.end(Ended::Exited(0));
    }
    // Its other threads stop before its memory goes.
    let waited = apic::now_us();
    while !runner.workers.borrow().is_empty() {
        runner.kick_workers();
        otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
        if apic::now_us() - waited > 2_000_000 && (apic::now_us() - waited) % 1_000_000 < 1000 {
            log!("OTW kernel: waiting for {} threads to stop", runner.workers.borrow().len());
        }
    }
    drop(hold);
    {
        let mut runners = RUNNERS.lock().unwrap();
        // Given up meanwhile by the watch over ending processes (#572),
        // which abandons the lock with this list held: the runner is no
        // longer this thread's to drop, and the thread stops here.
        if runner.lock.abandoned() {
            drop(runners);
            stop_thread(pid);
        }
        runners.retain(|&r| r != &runner as *const Runner as usize);
    }
    crate::desktop::program_ended(on_desktop);
    otw_vm::kernel::terminate::forget(core::mem::take(&mut crate::sched::current().thread));
    // Back to the kernel's tables before the program's go.
    Arch::clear_thread_block();
    let ended = runner.ended.borrow_mut().take().unwrap_or(Ended::Failed(String::from("stopped")));
    log!(
        "OTW kernel: {path} ran {} ms, {} system calls, {} threads (at {} ms)",
        (apic::now_us() - ran) / 1000,
        runner.api_calls.get(),
        runner.next_thread.get() - 1,
        apic::now_us() / 1000
    );
    if !matches!(ended, Ended::Exited(0)) {
        log!("OTW kernel: its last calls: {}", runner.recent_calls(40).join(", "));
    }
    // The functions OTW lacks that it called (stubbed), in the log.
    runner.syscalls.ended();
    otw_vm::win32::registry::flush();
    (ended, runner.state.clone())
}
