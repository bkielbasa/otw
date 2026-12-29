//! System calls that call the program back many times, run as jobs: a
//! state machine that says which of the program's functions to call next
//! and is told what it returned.
//!
//! A thread inside a system call cannot wait for another thread (OTW's
//! threads take turns, and one that a callback made from the subsystem
//! waits in has the subsystem's frame under it). So a 32-bit program that
//! asks for such a function by `GetProcAddress` (or imports it from a DLL
//! loaded at run time) gets a little machine code ([`STUB`]) instead: it
//! makes the calls itself, in the program's thread, between system calls
//! that drive the job. Its callbacks may then wait for other threads:
//! WiX's Burn extracts its payload with FDICopy on a thread whose callback
//! waits for the main thread's answer for every file, and its Windows
//! Installer UI callback talks to its other threads.
//!
//! Called as an import (or from 64-bit code), a job's calls are made from
//! inside the system call ([`run`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// The pseudo-DLL of the stub's system calls.
pub const DLL: &str = "OTW_JOBS.dll";

/// What a job wants next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Call the program's function with these arguments and say what it
    /// returned (stdcall or cdecl: the stub keeps the stack either way).
    Call(u32, Vec<u32>),
    /// The same with the arguments whole: a 64-bit program's value that
    /// is pointer-sized (a handler's context, often a pointer to its own
    /// object above 4 GiB) reaches its function as it gave it (#2100).
    /// The function is called at its whole address (`x64::code_target`).
    CallWide(u32, Vec<u64>),
    /// The function returns this.
    Finish(u32),
}

/// What a job is: the state machine of one call (a leaf's: CABINET's
/// FDICopy, Windows Installer's installs).
pub trait Steps: core::fmt::Debug {
    /// The function called last returned `result`: what next.
    fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u32) -> Action;
    /// The job is over (its result given).
    fn finish(self: Box<Self>, ctx: &ApiContext);
}

/// A job in progress.
pub type Job = Box<dyn Steps>;

/// A function run as a job (a leaf's, [`crate::win32::dlls::Dll::jobs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Api {
    pub dll: &'static str,
    pub name: &'static str,
    pub ordinal: u16,
    /// Its argument count.
    pub args: u32,
    /// The bytes it pops (stdcall) on return.
    pub pops: u16,
}

/// Every leaf's functions run as jobs.
fn apis() -> impl Iterator<Item = &'static Api> {
    crate::win32::dlls::dlls().iter().flat_map(|leaf| leaf.jobs().iter())
}

/// The job function `name` (or `#ordinal`) of `dll`, of the registered
/// leaves.
pub fn find(dll: &str, name: &str) -> Option<&'static Api> {
    apis().find(|api| api.dll.eq_ignore_ascii_case(dll) && (api.name == name || name.strip_prefix('#').and_then(|o| o.parse::<u16>().ok()) == Some(api.ordinal)))
}

#[derive(Debug, Default)]
pub struct JobState {
    jobs: HashMap<u32, Job>,
    /// Each function's stub in this process.
    stubs: HashMap<&'static str, u32>,
    /// The page the stubs are written to, and how much of it is used.
    page: Option<(u32, u32)>,
}

/// The stub (see the module's comment): it hands the address of its
/// arguments to `Start:<function>`, which gives a block (function to call
/// at +0, done flag at +4, argument count at +8, arguments from +12, the
/// result at +44); while not done it makes the call and reports the result
/// with `Next`; then `End` gives the function's result. The three
/// addresses and the size of the return's `ret n` are filled in.
pub const STUB: [u8; 0x43] = [
    0x55, // push ebp
    0x89, 0xE5, // mov ebp, esp
    0x53, // push ebx
    0x56, // push esi
    0x8D, 0x45, 0x08, // lea eax, [ebp + 8]
    0x50, // push eax
    0xB8, 0, 0, 0, 0, // mov eax, Start
    0xFF, 0xD0, // call eax
    0x89, 0xC3, // mov ebx, eax
    0x83, 0x7B, 0x04, 0x00, // again: cmp dword [ebx + 4], 0
    0x75, 0x1D, // jne done
    0x89, 0xE6, // mov esi, esp
    0x8B, 0x4B, 0x08, // mov ecx, [ebx + 8]
    0xE3, 0x07, // push: jecxz call
    0xFF, 0x74, 0x8B, 0x08, // push dword [ebx + ecx*4 + 8]
    0x49, // dec ecx
    0xEB, 0xF7, // jmp push
    0xFF, 0x13, // call: call [ebx]
    0x89, 0xF4, // mov esp, esi
    0x50, // push eax
    0x53, // push ebx
    0xB8, 0, 0, 0, 0, // mov eax, Next
    0xFF, 0xD0, // call eax
    0xEB, 0xDD, // jmp again
    0x53, // done: push ebx
    0xB8, 0, 0, 0, 0, // mov eax, End
    0xFF, 0xD0, // call eax
    0x5E, // pop esi
    0x5B, // pop ebx
    0x5D, // pop ebp
    0xC2, 0, 0, // ret n
];

const BLOCK_SIZE: u32 = 48;

/// The stub of `dll!name` in a 32-bit process, if it is a job (written on
/// first use).
pub fn native_address(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str) -> Option<u32> {
    if memory.ptr_size() != 4 {
        return None;
    }
    let &Api { name: api, pops, .. } = find(dll, name)?;
    if let Some(&at) = ctx.shared.borrow().jobs.stubs.get(api) {
        return Some(at);
    }
    let start = crate::win32::kernel32::import_thunk(ctx, DLL, &format!("Start:{api}"))?;
    let next = crate::win32::kernel32::import_thunk(ctx, DLL, "Next")?;
    let end = crate::win32::kernel32::import_thunk(ctx, DLL, "End")?;
    let mut code = STUB.to_vec();
    for (at, address) in [(0x0A, start), (0x2D, next), (0x37, end)] {
        code[at..at + 4].copy_from_slice(&address.to_le_bytes());
    }
    code[0x41..0x43].copy_from_slice(&pops.to_le_bytes());
    let (page, used) = match ctx.shared.borrow().jobs.page {
        Some((page, used)) if used + 0x50 <= 0x1000 => (page, used),
        _ => (memory.map_region(crate::kernel::memory::POOL_BASE, 0x1000)?, 0),
    };
    memory.write_bytes(page + used, &code)?;
    let mut shared = ctx.shared.borrow_mut();
    shared.jobs.page = Some((page, used + 0x50));
    shared.jobs.stubs.insert(api, page + used);
    Some(page + used)
}

/// Run a job from inside a system call: each call made from here.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut job: Job, mut action: Action) -> u32 {
    let value = loop {
        match action {
            Action::Finish(value) => break value,
            Action::Call(function, ref args) => {
                let result = memory.call_guest(function, args).unwrap_or(u32::MAX);
                action = job.step(ctx, &mut *memory, result);
            }
            Action::CallWide(function, ref args) => {
                let target = crate::win32::x64::code_target(ctx, function);
                let result = memory.call_guest_at(target, args).map_or(u32::MAX, |value| value as u32);
                action = job.step(ctx, &mut *memory, result);
            }
        }
    };
    job.finish(ctx);
    value
}

/// Write a job's next action into its block (and end it when it is done).
fn post(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, job: Option<Job>, action: Action) {
    let mut bytes = vec![0u8; BLOCK_SIZE as usize];
    // (The stub is a 32-bit process's: its values are 32 bits.)
    let call = match action {
        Action::Call(function, args) => Ok((function, args)),
        Action::CallWide(function, args) => Ok((function, args.into_iter().map(|value| value as u32).collect())),
        Action::Finish(value) => Err(value),
    };
    match call {
        Ok((function, args)) => {
            bytes[0..4].copy_from_slice(&function.to_le_bytes());
            bytes[8..12].copy_from_slice(&(args.len().min(8) as u32).to_le_bytes());
            for (index, arg) in args.iter().take(8).enumerate() {
                bytes[12 + index * 4..16 + index * 4].copy_from_slice(&arg.to_le_bytes());
            }
            if let Some(job) = job {
                ctx.shared.borrow_mut().jobs.jobs.insert(block, job);
            }
        }
        Err(value) => {
            bytes[4] = 1;
            bytes[44..48].copy_from_slice(&value.to_le_bytes());
            if let Some(job) = job {
                job.finish(ctx);
            }
        }
    }
    let _ = memory.write_bytes(block, &bytes);
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "Next" => 2,
        "End" => 1,
        _ if name.strip_prefix("Start:").is_some_and(|api| apis().any(|a| a.name == api)) => 1,
        _ => return None,
    })
}

/// A job for `api`, started on its arguments by its leaf: the job and
/// its first action (or only the result, for a call that is over at once).
fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, api: &str, args: &[u32]) -> (Option<Job>, Action) {
    crate::win32::dlls::dlls().iter().find_map(|leaf| leaf.start_job(ctx, &mut *memory, api, args)).unwrap_or((None, Action::Finish(0)))
}

/// A job function called directly (an import, or 64-bit code).
pub fn call_directly(ctx: &ApiContext, memory: &mut dyn GuestMemory, api: &str, args: &[u32]) -> u32 {
    match start(ctx, memory, api, args) {
        (Some(job), action) => run(ctx, memory, job, action),
        (None, Action::Finish(value)) => value,
        (None, Action::Call(..) | Action::CallWide(..)) => 0,
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let value = match name {
        // (block, what the call returned)
        "Next" => {
            let job = ctx.shared.borrow_mut().jobs.jobs.remove(&args[0]);
            match job {
                Some(mut job) => {
                    let action = job.step(ctx, &mut *memory, args[1]);
                    post(ctx, memory, args[0], Some(job), action); // guard: values (OTW's own job block, below 4 GiB)
                }
                None => post(ctx, memory, args[0], None, Action::Finish(0)), // guard: values (OTW's own job block)
            }
            0
        }
        "End" => {
            let value = memory.read_u32(args[0] + 44).unwrap_or(0); // guard: values (OTW's own job block, below 4 GiB)
            ctx.shared.borrow_mut().heap.free(args[0]);
            value
        }
        // (&the function's arguments) -> block.
        _ => {
            let api = name.strip_prefix("Start:")?;
            let &Api { args: arg_count, .. } = apis().find(|a| a.name == api)?;
            let block = ctx.shared.borrow_mut().heap.alloc(BLOCK_SIZE).unwrap_or(0);
            // (Only a 32-bit program's stub calls this: `native_address`.)
            let api_args: Vec<u32> = (0..arg_count).map(|i| memory.read_u32(args[0] + i * 4).unwrap_or(0)).collect(); // guard: values (a 32-bit program's stack)
            let (job, action) = start(ctx, memory, api, &api_args);
            post(ctx, memory, block, job, action);
            block
        }
    };
    Some(ApiOutcome::new(value, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_jumps_land_on_instructions() {
        // jne done, jecxz call, jmp push, jmp again.
        let target = |at: usize| (at as isize + 2 + STUB[at + 1] as i8 as isize) as usize;
        assert_eq!(target(0x16), 0x35);
        assert_eq!(target(0x1D), 0x26);
        assert_eq!(target(0x24), 0x1D);
        assert_eq!(target(0x33), 0x12);
        assert_eq!(&STUB[0x35..0x37], &[0x53, 0xB8]);
        assert_eq!(&STUB[0x3F..0x41], &[0x5D, 0xC2]);
    }

    #[test]
    fn a_function_no_leaf_runs_as_a_job_is_none() {
        // The leaves' jobs (MSI's, the cabinet's) are found by name and
        // ordinal in `otw-vm`'s `leaves::tests` (#405).
        assert!(find("msi.dll", "MsiCloseHandle").is_none());
        assert_eq!(arg_count("Start:Nothing"), None);
    }
}
