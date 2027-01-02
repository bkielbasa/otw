//! DBGHELP's `MiniDumpWriteDump`: a minidump of a process, written to a
//! file, as crash reporters (Breakpad, in Firefox) make one.
//!
//! The dump has the streams a reader needs to make sense of a crash: the
//! system (processor, Windows version), the process (its id and start),
//! its threads, each with its context and stack (#508; a thread running
//! its own code on a CPU of its own is suspended for it first, #642),
//! its modules (where each image is, its time stamp and path),
//! the exception with its thread's context when one is given, and the
//! caller's own streams. Handle data is not in it (what MiniDumpNormal
//! leaves out too), and a callback is not asked what to add.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{alloc, fail, own_process, win32};
use crate::kernel::{context64, context_arm64, memory::FullRegisters};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_WRITE_FAULT: u32 = 29;

/// MINIDUMP_SIGNATURE, MINIDUMP_VERSION.
const SIGNATURE: u32 = 0x504D_444D;
const VERSION: u32 = 0xA793;

/// MINIDUMP_STREAM_TYPE.
const THREAD_LIST: u32 = 3;
const MODULE_LIST: u32 = 4;
const MEMORY_LIST: u32 = 5;
const EXCEPTION: u32 = 6;
const SYSTEM_INFO: u32 = 7;
const MISC_INFO: u32 = 15;

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "MiniDumpWriteDump").then_some(7)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    (name == "MiniDumpWriteDump").then(|| write_dump(ctx, memory, a))
}

/// What goes in a dump.
#[derive(Clone, Debug, Default)]
pub struct Dump {
    pub pid: u32,
    pub x64: bool,
    /// Seconds since 1970 when the process started.
    pub created: u32,
    pub time: u32,
    pub flags: u64,
    pub processors: u8,
    /// Windows' version: major, minor, build.
    pub version: (u32, u32, u32),
    /// The threads, each with what is known of it.
    pub threads: Vec<Thread>,
    pub modules: Vec<Module>,
    /// The exception: its thread, its record (as MINIDUMP_EXCEPTION) and
    /// its context.
    pub exception: Option<(u32, [u8; 152], Vec<u8>)>,
    /// The caller's streams: type and contents.
    pub user: Vec<(u32, Vec<u8>)>,
    /// An ARM64 process (the system's processor then is ARM64).
    pub arm64: bool,
    /// More memory: where each range starts, its bytes (the code round
    /// the faulting instruction, WerRegisterMemoryBlock's blocks). Ranges
    /// that overlap a stack or one before are left out.
    pub memory: Vec<(u64, Vec<u8>)>,
}

/// A thread in a dump.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Thread {
    pub id: u32,
    /// Its TEB (0: not known).
    pub teb: u64,
    /// Its CONTEXT's bytes (empty: none; the exception's thread has the
    /// exception's context).
    pub context: Vec<u8>,
    /// Its stack memory: where it starts, its bytes (a debugger walks it).
    pub stack: Option<(u64, Vec<u8>)>,
}

impl Thread {
    pub fn new(id: u32) -> Self {
        Self { id, ..Self::default() }
    }
}

/// A module in a dump.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Module {
    pub base: u64,
    pub size: u32,
    pub stamp: u32,
    pub checksum: u32,
    pub path: String,
    /// Its CodeView record (`RSDS`, GUID, age, PDB path) from the image's
    /// debug directory: what debuggers match symbols by.
    pub codeview: Vec<u8>,
    /// Its VS_FIXEDFILEINFO, from its version resource (#508): the file
    /// and product versions readers show.
    pub version: Option<[u8; 52]>,
}

impl Module {
    pub fn new(base: u64, size: u32, path: String) -> Self {
        Self { base, size, path, ..Self::default() }
    }
}

/// The dump's bytes.
pub fn bytes(dump: &Dump) -> Vec<u8> {
    // Streams, each (type, contents, where its own RVAs point: patched
    // once placed).
    let mut streams: Vec<(u32, Vec<u8>)> = Vec::new();
    // Data the streams point at (strings, contexts), after the streams.
    let mut tail: Vec<u8> = Vec::new();
    // (stream index, offset in it, offset in `tail`): RVAs to fill in.
    let mut fixups: Vec<(usize, usize, usize)> = Vec::new();
    let string = |tail: &mut Vec<u8>, text: &str| -> usize {
        while tail.len() % 4 != 0 {
            tail.push(0);
        }
        let at = tail.len();
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        tail.extend_from_slice(&(units.len() as u32).to_le_bytes());
        tail.extend_from_slice(&units);
        tail.extend_from_slice(&[0, 0]);
        at
    };

    // MINIDUMP_SYSTEM_INFO.
    let mut system = Vec::new();
    system.extend_from_slice(&(if dump.arm64 { 12u16 } else if dump.x64 { 9 } else { 0 }).to_le_bytes()); // ARM64 / AMD64 / INTEL
    system.extend_from_slice(&6u16.to_le_bytes()); // level
    system.extend_from_slice(&0u16.to_le_bytes()); // revision
    system.push(dump.processors.max(1));
    system.push(1); // VER_NT_WORKSTATION
    let (major, minor, build) = dump.version;
    for value in [major, minor, build, 2] {
        system.extend_from_slice(&value.to_le_bytes());
    }
    let csd = string(&mut tail, "");
    fixups.push((streams.len(), system.len(), csd));
    system.extend_from_slice(&0u32.to_le_bytes()); // CSDVersionRva
    system.extend_from_slice(&[0; 4]); // suite mask, reserved
    system.extend_from_slice(&[0; 24]); // CPU
    streams.push((SYSTEM_INFO, system));

    // MINIDUMP_MISC_INFO: the process id and its start.
    let mut misc = Vec::new();
    for value in [24u32, 0x1 | 0x2, dump.pid, dump.created, 0, 0] {
        misc.extend_from_slice(&value.to_le_bytes());
    }
    streams.push((MISC_INFO, misc));

    // MINIDUMP_THREAD_LIST: each thread's stack and context, as far as
    // the dump has them; the exception's thread has the exception's
    // context.
    let mut threads = (dump.threads.len() as u32).to_le_bytes().to_vec();
    let place = |tail: &mut Vec<u8>, data: &[u8]| -> usize {
        while tail.len() % 16 != 0 {
            tail.push(0);
        }
        let at = tail.len();
        tail.extend_from_slice(data);
        at
    };
    let context = dump.exception.as_ref().map(|(thread, _, context)| (*thread, place(&mut tail, context), context.len()));
    // The stacks: where each starts, where its bytes are, how many.
    let mut stacks: Vec<(u64, usize, usize)> = Vec::new();
    for thread in &dump.threads {
        threads.extend_from_slice(&thread.id.to_le_bytes());
        threads.extend_from_slice(&[0; 8]); // suspend count, priority class
        threads.extend_from_slice(&0u32.to_le_bytes()); // priority
        threads.extend_from_slice(&thread.teb.to_le_bytes());
        // Its stack (MINIDUMP_MEMORY_DESCRIPTOR), if the dump has it (one
        // overlapping another's is left out: a reader takes the memory
        // list's ranges as distinct).
        let stack = thread.stack.as_ref().filter(|(start, data)| {
            let end = start + data.len() as u64;
            !data.is_empty() && !stacks.iter().any(|&(s, _, size)| *start < s + size as u64 && s < end)
        });
        match stack {
            Some((start, data)) => {
                let at = place(&mut tail, data);
                stacks.push((*start, at, data.len()));
                threads.extend_from_slice(&start.to_le_bytes());
                threads.extend_from_slice(&(data.len() as u32).to_le_bytes());
                fixups.push((streams.len(), threads.len(), at));
                threads.extend_from_slice(&0u32.to_le_bytes());
            }
            None => threads.extend_from_slice(&[0; 16]),
        }
        // The exception's context for its thread, else the thread's own.
        let chosen = match context {
            Some((id, at, size)) if id == thread.id => Some((at, size)),
            _ => (!thread.context.is_empty()).then(|| (place(&mut tail, &thread.context), thread.context.len())),
        };
        match chosen {
            Some((at, size)) => {
                threads.extend_from_slice(&(size as u32).to_le_bytes());
                fixups.push((streams.len(), threads.len(), at));
                threads.extend_from_slice(&0u32.to_le_bytes());
            }
            _ => threads.extend_from_slice(&[0; 8]),
        }
    }
    streams.push((THREAD_LIST, threads));

    // MINIDUMP_MEMORY_LIST: the stacks again, where debuggers read
    // memory, and the other ranges, none overlapping another.
    let mut ranges = stacks;
    for (start, data) in &dump.memory {
        let end = start.saturating_add(data.len() as u64);
        if data.is_empty() || ranges.iter().any(|&(s, _, size)| *start < s + size as u64 && s < end) {
            continue;
        }
        while tail.len() % 16 != 0 {
            tail.push(0);
        }
        ranges.push((*start, tail.len(), data.len()));
        tail.extend_from_slice(data);
    }
    if !ranges.is_empty() {
        let mut memory = (ranges.len() as u32).to_le_bytes().to_vec();
        for (start, at, size) in ranges {
            memory.extend_from_slice(&start.to_le_bytes());
            memory.extend_from_slice(&(size as u32).to_le_bytes());
            fixups.push((streams.len(), memory.len(), at));
            memory.extend_from_slice(&0u32.to_le_bytes());
        }
        streams.push((MEMORY_LIST, memory));
    }

    // MINIDUMP_MODULE_LIST.
    let mut modules = (dump.modules.len() as u32).to_le_bytes().to_vec();
    for module in &dump.modules {
        modules.extend_from_slice(&module.base.to_le_bytes());
        for value in [module.size, module.checksum, module.stamp] {
            modules.extend_from_slice(&value.to_le_bytes());
        }
        let name = string(&mut tail, &module.path);
        fixups.push((streams.len(), modules.len(), name));
        modules.extend_from_slice(&0u32.to_le_bytes());
        // VS_FIXEDFILEINFO: the image's, or none (readers then show no
        // version, not 0.0.0.0).
        modules.extend_from_slice(&module.version.unwrap_or([0; 52]));
        // CvRecord (MINIDUMP_LOCATION_DESCRIPTOR), then no misc record.
        if module.codeview.is_empty() {
            modules.extend_from_slice(&[0; 8]);
        } else {
            while tail.len() % 4 != 0 {
                tail.push(0);
            }
            let at = tail.len();
            tail.extend_from_slice(&module.codeview);
            modules.extend_from_slice(&(module.codeview.len() as u32).to_le_bytes());
            fixups.push((streams.len(), modules.len(), at));
            modules.extend_from_slice(&0u32.to_le_bytes());
        }
        modules.extend_from_slice(&[0; 8]); // MiscRecord
        modules.extend_from_slice(&[0; 16]); // reserved
    }
    streams.push((MODULE_LIST, modules));

    // MINIDUMP_EXCEPTION_STREAM.
    if let (Some((thread, record, _)), Some((_, at, size))) = (&dump.exception, context) {
        let mut exception = thread.to_le_bytes().to_vec();
        exception.extend_from_slice(&[0; 4]);
        exception.extend_from_slice(record);
        exception.extend_from_slice(&(size as u32).to_le_bytes());
        fixups.push((streams.len(), exception.len(), at));
        exception.extend_from_slice(&0u32.to_le_bytes());
        streams.push((EXCEPTION, exception));
    }
    for (kind, data) in &dump.user {
        streams.push((*kind, data.clone()));
    }

    // Lay out: header, directory, streams (4-aligned), the tail.
    let directory = 32usize;
    let mut offset = directory + 12 * streams.len();
    let mut places = Vec::new();
    for (_, data) in &streams {
        offset = (offset + 3) & !3;
        places.push(offset);
        offset += data.len();
    }
    let tail_at = (offset + 15) & !15;
    for (stream, within, target) in fixups {
        let rva = (tail_at + target) as u32;
        streams[stream].1[within..within + 4].copy_from_slice(&rva.to_le_bytes());
    }
    let mut out = Vec::with_capacity(tail_at + tail.len());
    for value in [SIGNATURE, VERSION, streams.len() as u32, directory as u32, 0, dump.time] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&dump.flags.to_le_bytes());
    for ((kind, data), place) in streams.iter().zip(&places) {
        for value in [*kind, data.len() as u32, *place as u32] {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    for ((_, data), place) in streams.iter().zip(&places) {
        out.resize(*place, 0);
        out.extend_from_slice(data);
    }
    out.resize(tail_at, 0);
    out.extend_from_slice(&tail);
    out
}

/// MiniDumpWriteDump(process, process id, file, type, &exception, &user
/// streams, &callback).
pub fn write_dump(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let me = ctx.shared.borrow().pid;
    let pid = match own_process(ctx, a[0]) {
        Some(true) => me,
        Some(false) => crate::win32::sync::process_id(ctx, a[0] as u32).unwrap_or(0),
        None => return fail(ctx, ERROR_INVALID_HANDLE),
    };
    if a[1] as u32 != pid || a[2] as u32 == 0 || a[2] as u32 == u32::MAX {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let info = crate::win32::procs::find(pid);
    let x64 = if pid == me { ctx.shared.borrow().x64 } else { info.as_ref().map_or(true, |i| i.x64) };
    let mut dump = Dump {
        pid,
        x64,
        created: info.as_ref().map_or(0, |i| (i.created / 1_000_000).max(0) as u32),
        time: crate::win32::clock::now_secs().max(0) as u32,
        flags: a[3] & 0xFFFF_FFFF,
        processors: crate::platform::load::cpu_count().min(255) as u8,
        version: {
            let version = crate::win32::unicode::os_version(ctx);
            if pid == me { (version.major, version.minor, version.build) } else { (10, 0, 19045) }
        },
        ..Dump::default()
    };
    let current = memory.current_thread();
    let ids: Vec<u32> = match &info {
        _ if pid == me => own_thread_ids(ctx, current),
        Some(info) if !info.threads.is_empty() => info.threads.clone(),
        _ => vec![current],
    };
    dump.threads = if pid == me {
        // Every thread's context and stack (#508); the caller's where its
        // call to MiniDumpWriteDump returns.
        let arm64 = memory.is_arm64();
        let mut threads = own_threads(ctx, memory, &ids, current, x64, arm64);
        if let Some(mut full) = current_registers(memory, x64, arm64) {
            let wide = x64 || arm64;
            crate::kernel::memory::at_call_return(&mut full, wide, arm64, &mut |at| u32::try_from(at).ok().and_then(|at| memory.read_ptr(at)));
            for thread in threads.iter_mut().filter(|t| t.id == current) {
                thread.stack = thread_stack(memory, stack_pointer(&full, arm64), thread.teb, wide);
                thread.context = context_of(&full, x64, arm64);
            }
        }
        threads
    } else {
        ids.iter().map(|&id| Thread::new(id)).collect()
    };
    dump.modules = match &info {
        Some(info) if !info.modules.is_empty() => info.modules.iter().map(|m| Module::new(m.base, m.size, m.path.clone())).collect(),
        _ if pid == me => own_modules(ctx),
        _ => Vec::new(),
    };
    if pid == me {
        // Time stamps and checksums from the images' headers.
        stamp_modules(memory, &mut dump.modules);
    }
    // MINIDUMP_EXCEPTION_INFORMATION (packed to 4): thread, pointers,
    // whether they are the target's. Another process's pointers are not
    // read here.
    let exception = a[4] as u32;
    if exception != 0 {
        let thread = memory.read_u32(exception).unwrap_or(0);
        let pointers = if memory.ptr_size() == 8 { memory.read_u64(exception + 4).unwrap_or(0) } else { memory.read_u32(exception + 4).unwrap_or(0) as u64 } as u32;
        let client = memory.read_u32(exception + memory.ptr_size() + 4).unwrap_or(0) != 0;
        if pointers != 0 && (pid == me || !client) {
            dump.exception = exception_of(memory, pointers, x64).map(|(record, context)| (thread, record, context));
        }
    }
    // MINIDUMP_USER_STREAM_INFORMATION (packed to 4): count, array of
    // (type, size, buffer).
    let streams = a[5] as u32;
    if streams != 0 {
        let count = memory.read_u32(streams).unwrap_or(0).min(256);
        let array = memory.read_ptr(streams + 4).unwrap_or(0) as u32;
        // 64 MiB of the program's streams in all (256 could name the same
        // 64 MiB buffer: 16 GiB of copies, #348).
        let mut left: u32 = 64 << 20;
        for index in 0..count {
            let entry = array + index * (8 + memory.ptr_size());
            let kind = memory.read_u32(entry).unwrap_or(0);
            let size = memory.read_u32(entry + 4).unwrap_or(0).min(left);
            left -= size;
            let buffer = memory.read_ptr(entry + 8).unwrap_or(0) as u32;
            dump.user.push((kind, memory.read_bytes(buffer, size as usize).unwrap_or_default()));
        }
    }
    let bytes = bytes(&dump);
    let buffer = alloc(ctx, bytes.len() as u32 + 8);
    if buffer == 0 {
        return fail(ctx, 8);
    }
    let _ = memory.write_bytes(buffer, &bytes);
    let written_at = buffer + bytes.len() as u32;
    let done = win32(ctx, memory, "KERNEL32.dll", "WriteFile", &[a[2] as u32, buffer, bytes.len() as u32, written_at, 0]);
    let written = memory.read_u32(written_at).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(buffer);
    if done == 0 || written as usize != bytes.len() {
        return fail(ctx, ERROR_WRITE_FAULT);
    }
    1
}

/// A dump of this process when an exception nobody handled ends it
/// (#28: what Windows Error Reporting keeps in `%LOCALAPPDATA%\CrashDumps`):
/// the system, the process, its threads and modules, the exception with
/// its context, and the faulting thread's stack (up to 64 KiB from its
/// stack pointer), so that a debugger can walk it.
pub fn crash_dump(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, context: u32) -> Vec<u8> {
    let me = ctx.shared.borrow().pid;
    let x64 = memory.ptr_size() == 8;
    let arm64 = memory.is_arm64();
    let info = crate::win32::procs::find(me);
    let version = crate::win32::unicode::os_version(ctx);
    let current = memory.current_thread();
    let mut dump = Dump {
        pid: me,
        x64,
        arm64,
        created: info.as_ref().map_or(0, |i| (i.created / 1_000_000).max(0) as u32),
        time: crate::win32::clock::now_secs().max(0) as u32,
        processors: crate::platform::load::cpu_count().min(255) as u8,
        version: (version.major, version.minor, version.build),
        ..Dump::default()
    };
    let ids = own_thread_ids(ctx, current);
    // Every thread with its context and stack, as far as they can be
    // read (#508); the faulting one's from the exception, below.
    dump.threads = own_threads(ctx, memory, &ids, current, x64, arm64);
    dump.modules = own_modules(ctx);
    stamp_modules(memory, &mut dump.modules);
    // WerRegisterMemoryBlock's blocks.
    let blocks = ctx.shared.borrow().nt6.wer.blocks.clone();
    for (start, size) in blocks {
        if let Some(bytes) = u32::try_from(start).ok().and_then(|at| memory.read_bytes(at, size.min(super::wer::MAX_BLOCK) as usize)) {
            dump.memory.push((start, bytes));
        }
    }
    let Some((record_bytes, mut context_bytes)) = exception_from(memory, record, context, x64, arm64) else {
        return bytes(&dump);
    };
    mark_context(&mut context_bytes, x64, arm64);
    // The code round the faulting instruction, for a debugger to show it
    // with no copy of the image at hand.
    let address = u64::from_le_bytes(record_bytes[16..24].try_into().unwrap_or([0; 8]));
    if let Some((start, bytes)) = around(memory, address) {
        dump.memory.insert(0, (start, bytes));
    }
    // The stack pointer in the context: CONTEXT.Rsp, Sp (ARM64), Esp.
    let sp_at = if arm64 { 0x100 } else if x64 { 0x98 } else { 0xC4 };
    let sp = context_bytes.get(sp_at..sp_at + if x64 { 8 } else { 4 }).map_or(0, |b| b.iter().rev().fold(0u64, |v, &byte| v << 8 | byte as u64));
    dump.exception = Some((current, record_bytes, context_bytes));
    for thread in dump.threads.iter_mut().filter(|t| t.id == current) {
        thread.stack = thread_stack(memory, sp, thread.teb, x64);
    }
    bytes(&dump)
}

/// GetThreadContext (#508, #642): thread `id`'s registers (the caller's
/// where its call returns; another's as `sync::stopped_registers` gives
/// them: off the CPU, in a call, or stopped by SuspendThread on a CPU of
/// its own) into the CONTEXT at `at`. As on Windows only the parts its
/// ContextFlags name are written ([`context_parts`]; the others stay as
/// the caller left them), and ContextFlags gets the processor's bit.
/// False when they cannot be read.
pub fn thread_context(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, at: u64) -> bool {
    let (x64, arm64) = (memory.ptr_size() == 8, memory.is_arm64());
    let current = id == memory.current_thread();
    let full = if current {
        current_registers(memory, x64, arm64).map(|mut full| {
            crate::kernel::memory::at_call_return(&mut full, x64 || arm64, arm64, &mut |va| memory.read_ptr_at(va));
            // (Inside NTDLL's NtGetContextThread, as on Windows, #1722.)
            super::thread_ctx::shape_own(ctx, &mut full, x64);
            full
        })
    } else {
        crate::win32::sync::stopped_registers(ctx, memory, id)
    };
    let Some(mut full) = full else { return false };
    // (Its debug registers, as kept for it, #1106.)
    super::ctx_state::load_debug(&mut full, id, x64 || arm64, current);
    // (In a system call: the caller itself, a thread in a wait, #1105.)
    let in_call = current || crate::kernel::suspend::parked(id).is_some_and(|p| p.in_call) || ctx.shared.borrow().sync.waits.contains_key(&id);
    write_context(memory, &full, at, x64, arm64, in_call)
}

/// `full` into the CONTEXT at `at` (AMD64's, ARM64's or x86's as `x64`
/// and `arm64` say): only the parts its ContextFlags name, and
/// ContextFlags gets the processor's bit, as GetThreadContext does
/// (another process's thread too, #1108; WOW64's from a 64-bit caller),
/// the bits it does not know dropped and CONTEXT_EXCEPTION_REQUEST
/// answered (`in_call`: the thread is in a system call, #1105).
pub fn write_context(memory: &mut dyn GuestMemory, full: &FullRegisters, at: u64, x64: bool, arm64: bool, in_call: bool) -> bool {
    let flags_at = u64::from(context_flags_at(x64, arm64));
    let Some(flags) = memory.read_u32_at(at + flags_at) else { return false };
    let bytes = full_context(full, x64, arm64);
    for (from, to) in context_parts(flags, x64, arm64) {
        if memory.write_bytes_at(at + from as u64, &bytes[from..to]).is_none() {
            return false;
        }
    }
    if flags & super::thread_ctx::CONTEXT_XSTATE != 0 {
        super::thread_ctx::write_xstate(memory, at, x64, arm64);
    }
    let answer = super::thread_ctx::answered_flags(flags, context_kind(x64, arm64), x64, arm64, in_call);
    memory.write_u32_at(at + flags_at, answer).is_some()
}

/// The CONTEXT at `at` SetThreadContext is given (laid out as `x64` and
/// `arm64` say) and the byte ranges of it that it changes
/// ([`settable_parts`]), for another process's thread (#1108).
pub fn given_context(memory: &mut dyn GuestMemory, at: u64, x64: bool, arm64: bool) -> Option<(Vec<u8>, Vec<(usize, usize)>)> {
    let given = memory.read_bytes_at(at, context_size(x64, arm64))?;
    let flags = u32::from_le_bytes(given[context_flags_at(x64, arm64) as usize..][..4].try_into().unwrap_or([0; 4]));
    Some((given, settable_parts(flags, x64, arm64)))
}

/// SetThreadContext (#642): thread `id`, not the caller, goes on from the
/// parts of the CONTEXT at `at` its ContextFlags name, the rest of its
/// registers as they were: CONTEXT_CONTROL and CONTEXT_INTEGER, and
/// CONTEXT_FLOATING_POINT (x64: FltSave and MxCsr; ARM64's V registers,
/// FPCR and FPSR; x86: FloatSave) and x86's CONTEXT_EXTENDED_REGISTERS,
/// as far as GetThreadContext gives them; CONTEXT_DEBUG_REGISTERS kept
/// for it (#1106). Segment registers are not changed. The thread must be
/// stopped in its own code (suspended, or running: stopped for the
/// change, see `sync::set_stopped_registers`).
pub fn set_thread_context(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, at: u64) -> bool {
    let (x64, arm64) = (memory.ptr_size() == 8, memory.is_arm64());
    let size = context_size(x64, arm64);
    let Some(given) = memory.read_bytes_at(at, size) else { return false };
    let flags = u32::from_le_bytes(given[context_flags_at(x64, arm64) as usize..][..4].try_into().unwrap_or([0; 4]));
    let parts = settable_parts(flags, x64, arm64);
    let set = crate::win32::sync::set_stopped_registers(ctx, memory, id, |registers| {
        *registers = merged_context(registers, &given, &parts, x64, arm64);
    });
    if set && !arm64 && flags & super::ctx_state::CONTEXT_DEBUG_REGISTERS != 0 {
        super::ctx_state::store_debug(id, &given, x64, crate::kernel::suspend::count(id) == 0);
    }
    set
}

/// `registers` with the byte ranges `parts` of the CONTEXT `given` put in.
pub fn merged_context(registers: &FullRegisters, given: &[u8], parts: &[(usize, usize)], x64: bool, arm64: bool) -> FullRegisters {
    let mut bytes = full_context(registers, x64, arm64);
    for &(from, to) in parts {
        bytes[from..to].copy_from_slice(&given[from..to]);
    }
    let mut merged = if arm64 {
        context_arm64::decode(&bytes)
    } else if x64 {
        context64::decode(&bytes)
    } else {
        decode32(&bytes)
    };
    // (The x87 and SSE state, from the parts that hold it, #1106.)
    super::ctx_state::take_state(&mut merged, registers, &bytes, parts, x64, arm64);
    merged.dr = registers.dr;
    // EFlags set are kept as Windows keeps them (#1105).
    let eflags_at = if x64 { 0x44 } else { 0xC0 };
    if !arm64 && parts.iter().any(|&(from, to)| (from..to).contains(&eflags_at)) {
        merged.eflags = super::thread_ctx::kept_eflags(merged.eflags);
    }
    merged
}

/// An x86 CONTEXT's integer and control registers.
fn decode32(bytes: &[u8]) -> FullRegisters {
    let at = |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4])) as u64;
    let mut full = FullRegisters::default();
    for (index, offset) in [0xB0, 0xAC, 0xA8, 0xA4, 0xC4, 0xB4, 0xA0, 0x9C].into_iter().enumerate() {
        full.gpr[index] = at(offset);
    }
    full.rip = at(0xB8);
    full.eflags = at(0xC0);
    full
}

/// Where a CONTEXT's ContextFlags are: AMD64's at 0x30, x86's and
/// ARM64's at 0.
fn context_flags_at(x64: bool, arm64: bool) -> u32 {
    if x64 && !arm64 { 0x30 } else { 0 }
}

/// The processor's bit of ContextFlags: CONTEXT_AMD64, CONTEXT_ARM64,
/// CONTEXT_i386.
fn context_kind(x64: bool, arm64: bool) -> u32 {
    if arm64 { 0x40_0000 } else if x64 { 0x10_0000 } else { 0x1_0000 }
}

/// A CONTEXT's size: AMD64's, ARM64's, x86's (with ExtendedRegisters).
fn context_size(x64: bool, arm64: bool) -> usize {
    if arm64 { 0x390 } else if x64 { 0x4D0 } else { 0x2CC }
}

/// The whole CONTEXT of a thread's registers, every part filled in as
/// far as OTW has it: [`context_of`], its x87 state (FltSave; x86's
/// FloatSave and ExtendedRegisters, with its SSE state) and its debug
/// registers (#1106), a fresh thread's x87 where the runner gave none.
fn full_context(full: &FullRegisters, x64: bool, arm64: bool) -> Vec<u8> {
    let mut bytes = context_of(full, x64, arm64);
    if !x64 && !arm64 {
        bytes.resize(0x2CC, 0);
    }
    super::ctx_state::put_state(&mut bytes, full, x64, arm64);
    bytes
}

/// The byte ranges of a CONTEXT that ContextFlags' parts name, as
/// Windows reads and writes them (scripts/windows-oracle/susp642.c:
/// GetThreadContext writes those and leaves the rest): CONTROL,
/// INTEGER, SEGMENTS, FLOATING_POINT, DEBUG_REGISTERS, and x86's
/// EXTENDED_REGISTERS.
pub fn context_parts(flags: u32, x64: bool, arm64: bool) -> Vec<(usize, usize)> {
    let table: &[(u32, &[(usize, usize)])] = if arm64 {
        &[
            // Cpsr; Fp, Lr, Sp, Pc.
            (0x1, &[(0x4, 0x8), (0xF0, 0x110)]),
            // X0-X28.
            (0x2, &[(0x8, 0xF0)]),
            // V0-V31, Fpcr, Fpsr.
            (0x4, &[(0x110, 0x318)]),
            // The debug registers.
            (0x8, &[(0x318, 0x390)]),
        ]
    } else if x64 {
        &[
            // SegCs; SegSs, EFlags; Rsp; Rip.
            (0x1, &[(0x38, 0x3A), (0x42, 0x48), (0x98, 0xA0), (0xF8, 0x100)]),
            // Rax-Rbx; Rbp-R15.
            (0x2, &[(0x78, 0x98), (0xA0, 0xF8)]),
            // SegDs, SegEs, SegFs, SegGs.
            (0x4, &[(0x3A, 0x42)]),
            // MxCsr; FltSave (the XMM registers in it).
            (0x8, &[(0x34, 0x38), (0x100, 0x300)]),
            // Dr0-Dr3, Dr6, Dr7.
            (0x10, &[(0x48, 0x78)]),
        ]
    } else {
        &[
            // Ebp, Eip, SegCs, EFlags, Esp, SegSs.
            (0x1, &[(0xB4, 0xCC)]),
            // Edi, Esi, Ebx, Edx, Ecx, Eax.
            (0x2, &[(0x9C, 0xB4)]),
            // SegGs, SegFs, SegEs, SegDs.
            (0x4, &[(0x8C, 0x9C)]),
            // FloatSave.
            (0x8, &[(0x1C, 0x8C)]),
            // Dr0-Dr3, Dr6, Dr7.
            (0x10, &[(0x4, 0x1C)]),
            // ExtendedRegisters.
            (0x20, &[(0xCC, 0x2CC)]),
        ]
    };
    table.iter().filter(|(bit, _)| flags & bit != 0).flat_map(|(_, ranges)| ranges.iter().copied()).collect()
}

/// The parts SetThreadContext changes: [`context_parts`] less the
/// segment and debug registers (those kept by thread: `ctx_state`).
pub(super) fn settable_parts(flags: u32, x64: bool, arm64: bool) -> Vec<(usize, usize)> {
    let keep = if arm64 { 0x1 | 0x2 | 0x4 } else if x64 { 0x1 | 0x2 | 0x8 } else { 0x1 | 0x2 | 0x8 | 0x20 };
    let mut parts = context_parts(flags & keep, x64, arm64);
    if !arm64 {
        // (Not the segment selectors inside CONTROL.)
        let selectors: &[(usize, usize)] = if x64 { &[(0x38, 0x3A), (0x42, 0x44)] } else { &[(0xBC, 0xC0), (0xC8, 0xCC)] };
        parts = parts.into_iter().flat_map(|range| split_out(range, selectors)).collect();
    }
    parts
}

/// `range` less the ranges `out`.
fn split_out(range: (usize, usize), out: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut pieces = vec![range];
    for &(cut_from, cut_to) in out {
        pieces = pieces
            .into_iter()
            .flat_map(|(from, to)| {
                if cut_to <= from || cut_from >= to {
                    vec![(from, to)]
                } else {
                    [(from, cut_from.max(from)), (cut_to.min(to), to)].into_iter().filter(|(a, b)| a < b).collect()
                }
            })
            .collect();
    }
    pieces
}

/// This process's threads now: the first one, those made since that have
/// not ended, and the running one, by id.
fn own_thread_ids(ctx: &ApiContext, current: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    let mut ids: Vec<u32> = core::iter::once(shared.main_thread).chain(crate::win32::sync::live_threads(&shared.sync)).chain([current]).filter(|&id| id != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The running thread's registers at its call (to be moved to where it
/// returns): a 32-bit thread's from `registers` (the CPU back ends give
/// `full_registers` for 64-bit processes).
pub fn current_registers(memory: &mut dyn GuestMemory, x64: bool, arm64: bool) -> Option<FullRegisters> {
    if x64 || arm64 {
        return memory.full_registers();
    }
    let r = memory.registers()?;
    let mut full = FullRegisters::default();
    for (slot, value) in [r.eax, r.ecx, r.edx, r.ebx, r.esp, r.ebp, r.esi, r.edi].into_iter().enumerate() {
        full.gpr[slot] = value as u64;
    }
    full.eflags = 0x202;
    // (Its x87 and SSE state, where the runner gives it, #1106.)
    if let Some(wide) = memory.full_registers() {
        full.x87 = wide.x87;
        full.mxcsr = wide.mxcsr;
        full.xmm = wide.xmm;
    }
    Some(full)
}

/// The most of a thread's stack a dump keeps.
const STACK_LIMIT: u64 = 64 * 1024;

/// The threads `ids` of this process for a dump: each one's TEB, and the
/// context and stack of each other than `current` that OTW can read
/// (#508: a thread off the CPU, or in a call; `current`'s are the
/// caller's to give). As Windows Error Reporting does, the other threads
/// are suspended first (#642), so that one running its own code on a CPU
/// of its own stops and is read where it stopped. They go on afterwards:
/// MiniDumpWriteDump's process goes on; a crash's ends right after its
/// dump (and its threads' suspend counts are not left behind).
fn own_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory, ids: &[u32], current: u32, x64: bool, arm64: bool) -> Vec<Thread> {
    let wide = x64 || arm64;
    // All asked at once: they stop together, each read once it has.
    // (Threads taking turns are all off the CPU already.)
    let mut suspended = Vec::new();
    let others = if memory.others_running() { ids } else { &[] };
    for &id in others.iter().filter(|&&id| id != current && !crate::win32::sync::thread_ended(ctx, id)) {
        if crate::kernel::suspend::suspend(id).is_some() {
            crate::win32::sync::ask_to_stop(ctx, memory, id);
            suspended.push(id);
        }
    }
    let threads = ids
        .iter()
        .map(|&id| {
            let teb = if id == current { Some(memory.current_tib() as u64) } else { memory.thread_teb(id) }.unwrap_or(0);
            let mut thread = Thread { id, teb, ..Thread::default() };
            if id != current && !crate::win32::sync::thread_ended(ctx, id) {
                if let Some(full) = crate::win32::sync::stopped_registers(ctx, memory, id) {
                    thread.stack = thread_stack(memory, stack_pointer(&full, arm64), teb, wide);
                    thread.context = context_of(&full, x64, arm64);
                }
            }
            thread
        })
        .collect();
    for id in suspended {
        crate::win32::sync::let_go(ctx, id);
    }
    threads
}

fn stack_pointer(full: &FullRegisters, arm64: bool) -> u64 {
    if arm64 { full.arm64_sp } else { full.gpr[4] }
}

/// A thread's stack from `sp` up to its TEB's StackBase (NT_TIB's second
/// pointer), [`STACK_LIMIT`] at most; that much when the TEB does not
/// say.
fn thread_stack(memory: &mut dyn GuestMemory, sp: u64, teb: u64, wide: bool) -> Option<(u64, Vec<u8>)> {
    let base_at = teb + if wide { 8 } else { 4 };
    let base = u32::try_from(base_at).ok().filter(|_| teb != 0).and_then(|at| if wide { memory.read_u64(at) } else { memory.read_u32(at).map(u64::from) });
    let limit = match base {
        Some(base) if base > sp => (base - sp).min(STACK_LIMIT),
        _ => STACK_LIMIT,
    };
    let bytes = read_stack(memory, sp, limit as usize);
    (!bytes.is_empty()).then_some((sp, bytes))
}

/// The CONTEXT of a thread's registers: AMD64's, ARM64's or x86's (the
/// control, integer and segment registers), its flags naming them.
fn context_of(full: &FullRegisters, x64: bool, arm64: bool) -> Vec<u8> {
    let mut bytes = if arm64 {
        context_arm64::encode(full)
    } else if x64 {
        context64::encode(full)
    } else {
        let mut bytes = vec![0u8; 0x2CC];
        let mut put = |at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        put(0, 0x1_0007); // CONTEXT_i386 | CONTROL | INTEGER | SEGMENTS
        for (at, selector) in [(0x8C, 0x2B), (0x90, 0x53), (0x94, 0x2B), (0x98, 0x2B), (0xBC, 0x23), (0xC8, 0x2B)] {
            put(at, selector);
        }
        // CONTEXT order (Eax, Ecx, Edx, Ebx, Esp, Ebp, Esi, Edi) into
        // x86's places.
        for (index, at) in [0xB0, 0xAC, 0xA8, 0xA4, 0xC4, 0xB4, 0xA0, 0x9C].into_iter().enumerate() {
            put(at, full.gpr[index] as u32);
        }
        put(0xB8, full.rip as u32);
        put(0xC0, full.eflags as u32);
        bytes
    };
    mark_context(&mut bytes, x64, arm64);
    bytes
}

/// The process's own modules, with their paths.
fn own_modules(ctx: &ApiContext) -> Vec<Module> {
    let program = String::from_utf8_lossy(&ctx.shared.borrow().program_path).into_owned();
    ctx.modules
        .borrow()
        .iter()
        .filter(|m| !m.going)
        .map(|m| {
            let path = if !m.path.is_empty() {
                String::from_utf8_lossy(&m.path).into_owned()
            } else if !program.is_empty() && program.rsplit(['\\', '/']).next().is_some_and(|name| name.eq_ignore_ascii_case(&m.name)) {
                program.clone()
            } else if m.name.contains('\\') {
                m.name.clone()
            } else {
                format!("C:\\Windows\\System32\\{}", m.name)
            };
            Module::new(m.image_base as u64, m.size, path)
        })
        .collect()
}

/// 256 bytes round `address` (fewer where they cannot be read).
fn around(memory: &mut dyn GuestMemory, address: u64) -> Option<(u64, Vec<u8>)> {
    let start = u32::try_from(address.checked_sub(128)?).ok()?;
    if let Some(bytes) = memory.read_bytes(start, 256) {
        return Some((start as u64, bytes));
    }
    // The instruction at the start of a page after one not there.
    let at = u32::try_from(address).ok()?;
    let end = (at | 0xFFF).checked_add(1)?;
    let length = (end - at).min(128) as usize;
    memory.read_bytes(at, length).map(|bytes| (address, bytes))
}

/// A context with no flags says what it holds as the processor's
/// CONTEXT_ALL less the debug registers would: readers (WinDbg) take a
/// context whose flags name no processor as no context.
fn mark_context(context: &mut [u8], x64: bool, arm64: bool) {
    // ContextFlags: ARM64's and x86's at 0, AMD64's at 0x30.
    let (at, kind, all) = if arm64 { (0, 0x40_0000, 0x40_0007u32) } else if x64 { (0x30, 0x10_0000, 0x10_000F) } else { (0, 0x1_0000, 0x1_000F) };
    let Some(field) = context.get_mut(at..at + 4) else { return };
    let flags = u32::from_le_bytes([field[0], field[1], field[2], field[3]]);
    if flags & kind == 0 {
        field.copy_from_slice(&(flags | all).to_le_bytes());
    }
}

/// The memory from `sp` up, page by page while it can be read, at most
/// `limit` bytes.
fn read_stack(memory: &mut dyn GuestMemory, sp: u64, limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = sp;
    while out.len() < limit && at != 0 {
        let page_end = (at | 0xFFF) + 1;
        let length = ((page_end - at) as usize).min(limit - out.len());
        let Some(bytes) = u32::try_from(at).ok().and_then(|a| memory.read_bytes(a, length)) else { break };
        out.extend_from_slice(&bytes);
        at = page_end;
    }
    out
}

/// Time stamps, checksums and CodeView records from the modules' headers.
fn stamp_modules(memory: &mut dyn GuestMemory, modules: &mut [Module]) {
    for module in modules {
        // A program mapped twice is at its high base, where it runs, read
        // at its low one (#1470).
        let Some(base) = crate::win32::vmem::images::low_base(memory, module.base) else { continue };
        if memory.read_bytes(base, 2).as_deref() != Some(b"MZ") {
            continue;
        }
        module.base = crate::win32::vmem::images::public_base(memory, base);
        let pe = base.wrapping_add(memory.read_u32(base + 0x3C).unwrap_or(0));
        module.stamp = memory.read_u32(pe.wrapping_add(8)).unwrap_or(0);
        module.checksum = memory.read_u32(pe.wrapping_add(0x58)).unwrap_or(0);
        module.codeview = codeview(memory, base, pe, module.size);
        module.version = fixed_file_info(memory, base);
    }
}

/// An image's VS_FIXEDFILEINFO: in its version resource (RT_VERSION,
/// the first language), after the VS_VERSION_INFO header, found by its
/// signature.
fn fixed_file_info(memory: &mut dyn GuestMemory, base: u32) -> Option<[u8; 52]> {
    use crate::win32::user::ResName;
    let (at, size) = crate::win32::user::find_resource(memory, base, &ResName::Id(16), &ResName::Id(1))?;
    let block = memory.read_bytes(at, size.min(4096) as usize)?;
    let start = block.windows(4).step_by(4).position(|w| w == 0xFEEF_04BDu32.to_le_bytes())? * 4;
    block.get(start..start + 52)?.try_into().ok()
}

/// IMAGE_DEBUG_TYPE_CODEVIEW.
const DEBUG_CODEVIEW: u32 = 2;

/// The CodeView record an image's debug directory points at (in the
/// mapped image), if it has one: `RSDS` (PDB 7.0) or `NB10` (PDB 2.0).
fn codeview(memory: &mut dyn GuestMemory, base: u32, pe: u32, size: u32) -> Vec<u8> {
    let optional = pe.wrapping_add(24);
    // The data directories: after PE32's optional header fields or PE32+'s.
    let (count_at, directories) = match memory.read_bytes(optional, 2).as_deref() {
        Some([0x0B, 0x01]) => (optional + 92, optional + 96),
        Some([0x0B, 0x02]) => (optional + 108, optional + 112),
        _ => return Vec::new(),
    };
    if memory.read_u32(count_at).unwrap_or(0) <= 6 {
        return Vec::new();
    }
    let (rva, length) = (memory.read_u32(directories + 6 * 8).unwrap_or(0), memory.read_u32(directories + 6 * 8 + 4).unwrap_or(0));
    if rva == 0 || rva >= size {
        return Vec::new();
    }
    for index in 0..(length / 28).min(16) {
        let entry = base.wrapping_add(rva) + index * 28;
        let kind = memory.read_u32(entry + 12).unwrap_or(0);
        let (data_size, data_rva) = (memory.read_u32(entry + 16).unwrap_or(0), memory.read_u32(entry + 20).unwrap_or(0));
        if kind != DEBUG_CODEVIEW || data_rva == 0 || data_size < 24 || data_size > 4096 || data_rva >= size {
            continue;
        }
        let Some(record) = memory.read_bytes(base.wrapping_add(data_rva), data_size as usize) else { continue };
        if record.starts_with(b"RSDS") || record.starts_with(b"NB10") {
            return record;
        }
    }
    Vec::new()
}

/// EXCEPTION_POINTERS at `at`: the record as MINIDUMP_EXCEPTION and the
/// context's bytes.
fn exception_of(memory: &mut dyn GuestMemory, at: u32, x64: bool) -> Option<([u8; 152], Vec<u8>)> {
    let (record, context) = if x64 {
        (memory.read_u64(at)? as u32, memory.read_u64(at + 8)? as u32)
    } else {
        (memory.read_u32(at)?, memory.read_u32(at + 4)?)
    };
    let arm64 = memory.is_arm64();
    exception_from(memory, record, context, x64, arm64)
}

/// The registers of an x86 CONTEXT, without ExtendedRegisters.
const X86_CONTEXT_REGISTERS: usize = 0xCC;

/// An exception's record (as MINIDUMP_EXCEPTION) and context's bytes.
fn exception_from(memory: &mut dyn GuestMemory, record: u32, context: u32, x64: bool, arm64: bool) -> Option<([u8; 152], Vec<u8>)> {
    let mut out = [0u8; 152];
    if x64 {
        // EXCEPTION_RECORD64 is MINIDUMP_EXCEPTION.
        out.copy_from_slice(&memory.read_bytes(record, 152)?);
        Some((out, memory.read_bytes(context, if arm64 { 0x390 } else { 0x4D0 })?))
    } else {
        let r = memory.read_bytes(record, 80)?;
        let word = |i: usize| u32::from_le_bytes([r[4 * i], r[4 * i + 1], r[4 * i + 2], r[4 * i + 3]]) as u64;
        out[0..4].copy_from_slice(&r[0..4]);
        out[4..8].copy_from_slice(&r[4..8]);
        out[8..16].copy_from_slice(&word(2).to_le_bytes());
        out[16..24].copy_from_slice(&word(3).to_le_bytes());
        out[24..28].copy_from_slice(&r[16..20]);
        for index in 0..15 {
            out[32 + 8 * index..40 + 8 * index].copy_from_slice(&word(5 + index).to_le_bytes());
        }
        // An exception's x86 CONTEXT is 0x2CC bytes with ExtendedRegisters
        // (#2618, #2861); a caller may give a shorter 0xCC-byte one without
        // them, or at the end of a page where the rest cannot be read (#487).
        let short = memory.read_bytes(context, X86_CONTEXT_REGISTERS)?;
        let context = match (short[0] & 0x20 != 0).then(|| memory.read_bytes(context, 0x2CC)).flatten() {
            Some(full) => full,
            None => {
                let mut padded = short;
                padded.resize(0x2CC, 0);
                padded[0] &= !0x20; // CONTEXT_EXTENDED_REGISTERS' own bit
                padded
            }
        };
        Some((out, context))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    /// The streams of a dump: type to (size, RVA).
    fn directory(bytes: &[u8]) -> Vec<(u32, u32, u32)> {
        let (count, at) = (u32_at(bytes, 8), u32_at(bytes, 12) as usize);
        (0..count as usize).map(|i| (u32_at(bytes, at + 12 * i), u32_at(bytes, at + 12 * i + 4), u32_at(bytes, at + 12 * i + 8))).collect()
    }

    fn stream(bytes: &[u8], kind: u32) -> &[u8] {
        let (_, size, rva) = directory(bytes).into_iter().find(|d| d.0 == kind).unwrap();
        &bytes[rva as usize..(rva + size) as usize]
    }

    fn string_at(bytes: &[u8], rva: u32) -> String {
        let length = u32_at(bytes, rva as usize) as usize;
        let units: Vec<u16> = bytes[rva as usize + 4..rva as usize + 4 + length].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    }

    #[test]
    fn a_dump_has_the_streams_a_reader_needs() {
        let mut record = [0u8; 152];
        record[0..4].copy_from_slice(&0xC000_0005u32.to_le_bytes());
        let dump = Dump {
            pid: 0x1004,
            x64: true,
            created: 1_700_000_000,
            time: 1_700_000_100,
            processors: 4,
            version: (10, 0, 19045),
            threads: vec![Thread { teb: 0x7FFD_0000, ..Thread::new(1) }, Thread::new(2)],
            modules: vec![Module { stamp: 0x6000_0000, checksum: 0x1234, ..Module::new(0x40_0000, 0x10_0000, "C:\\Program Files\\Mozilla Firefox\\firefox.exe".into()) }],
            exception: Some((1, record, vec![0xAB; 0x4D0])),
            user: vec![(0x4B6B_0001, b"annotations".to_vec())],
            ..Dump::default()
        };
        let bytes = bytes(&dump);
        assert_eq!(u32_at(&bytes, 0), SIGNATURE);
        assert_eq!(u32_at(&bytes, 4) & 0xFFFF, VERSION);
        let kinds: Vec<u32> = directory(&bytes).iter().map(|d| d.0).collect();
        assert_eq!(kinds, [SYSTEM_INFO, MISC_INFO, THREAD_LIST, MODULE_LIST, EXCEPTION, 0x4B6B_0001]);
        // Every stream lies within the file, 4-aligned.
        for (_, size, rva) in directory(&bytes) {
            assert!(rva % 4 == 0 && (rva + size) as usize <= bytes.len());
        }
        // The system: AMD64, Windows 10's version, four processors.
        let system = stream(&bytes, SYSTEM_INFO);
        assert_eq!(system.len(), 56);
        assert_eq!((u16::from_le_bytes([system[0], system[1]]), system[6]), (9, 4));
        assert_eq!(u32_at(system, 8), 10);
        assert_eq!(string_at(&bytes, u32_at(system, 24)), "");
        // The process.
        let misc = stream(&bytes, MISC_INFO);
        assert_eq!((u32_at(misc, 0), u32_at(misc, 8), u32_at(misc, 12)), (24, 0x1004, 1_700_000_000));
        // Threads: 48 bytes each; the exception's has its context.
        let threads = stream(&bytes, THREAD_LIST);
        assert_eq!((u32_at(threads, 0), threads.len()), (2, 4 + 2 * 48));
        assert_eq!(u32_at(threads, 4 + 40), 0x4D0);
        let context = u32_at(threads, 4 + 44) as usize;
        assert_eq!(&bytes[context..context + 0x4D0], &[0xAB; 0x4D0][..]);
        assert_eq!(u32_at(threads, 4 + 48 + 40), 0);
        // Modules: 108 bytes each, with the path.
        let modules = stream(&bytes, MODULE_LIST);
        assert_eq!((u32_at(modules, 0), modules.len()), (1, 4 + 108));
        assert_eq!(u32_at(modules, 4 + 8), 0x10_0000);
        assert_eq!(u32_at(modules, 4 + 16), 0x6000_0000);
        assert_eq!(string_at(&bytes, u32_at(modules, 4 + 20)), "C:\\Program Files\\Mozilla Firefox\\firefox.exe");
        // The exception: its thread, code and context.
        let exception = stream(&bytes, EXCEPTION);
        assert_eq!(exception.len(), 168);
        assert_eq!((u32_at(exception, 0), u32_at(exception, 8)), (1, 0xC000_0005));
        assert_eq!(u32_at(exception, 164) as usize, context);
        assert_eq!(stream(&bytes, 0x4B6B_0001), b"annotations");
    }

    #[test]
    fn a_thread_s_stack_is_in_its_entry_and_the_memory_list() {
        let dump = Dump {
            x64: true,
            threads: vec![Thread::new(1), Thread { teb: 0x7FFD_0000, stack: Some((0x7FF0_0100, vec![0xCD; 0x300])), ..Thread::new(7) }],
            ..Dump::default()
        };
        let bytes = bytes(&dump);
        let threads = stream(&bytes, THREAD_LIST);
        // Thread 1: no stack; thread 7: start, size and where.
        assert_eq!(&threads[4 + 24..4 + 40], &[0; 16]);
        let entry = &threads[4 + 48..];
        assert_eq!(u64::from_le_bytes(entry[24..32].try_into().unwrap()), 0x7FF0_0100);
        assert_eq!(u32_at(entry, 32), 0x300);
        let at = u32_at(entry, 36) as usize;
        assert_eq!(&bytes[at..at + 0x300], &[0xCD; 0x300][..]);
        let list = stream(&bytes, MEMORY_LIST);
        assert_eq!(list.len(), 4 + 16);
        assert_eq!(u32_at(list, 0), 1);
        assert_eq!(&list[4..16], &entry[24..36]);
        assert_eq!(u32_at(list, 16) as usize, at);
        // No stack, no memory list.
        let plain = super::bytes(&Dump::default());
        assert!(directory(&plain).iter().all(|d| d.0 != MEMORY_LIST));
        // An ARM64 process's dump says so.
        let arm = super::bytes(&Dump { x64: true, arm64: true, ..Dump::default() });
        assert_eq!(u16::from_le_bytes([stream(&arm, SYSTEM_INFO)[0], stream(&arm, SYSTEM_INFO)[1]]), 12);
    }

    #[test]
    fn a_crash_dump_has_the_exception_its_context_and_the_stack_from_its_pointer() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let pid = ctx.shared.borrow().pid;
        // EXCEPTION_RECORD64: an access violation at 0x40_1234.
        let _ = memory.write_u32(0x2000, 0xC000_0005);
        let _ = memory.write_bytes(0x2010, &0x40_1234u64.to_le_bytes());
        // CONTEXT: Rsp at 0x98, the stack there.
        let _ = memory.write_bytes(0x3000 + 0x98, &0x8_0F00u64.to_le_bytes());
        let _ = memory.write_bytes(0x8_0F00, b"return addresses");
        let bytes = crash_dump(&ctx, &mut memory, 0x2000, 0x3000);
        let exception = stream(&bytes, EXCEPTION);
        assert_eq!(u32_at(exception, 8), 0xC000_0005);
        assert_eq!(u64::from_le_bytes(exception[8 + 16..8 + 24].try_into().unwrap()), 0x40_1234);
        let context = u32_at(exception, 164) as usize;
        assert_eq!(u64::from_le_bytes(bytes[context + 0x98..context + 0xA0].try_into().unwrap()), 0x8_0F00);
        let misc = stream(&bytes, MISC_INFO);
        assert_eq!(u32_at(misc, 8), pid);
        let list = stream(&bytes, MEMORY_LIST);
        assert_eq!(u64::from_le_bytes(list[4..12].try_into().unwrap()), 0x8_0F00);
        // Up to 64 KiB, page by page from the pointer.
        assert_eq!(u32_at(list, 12), 64 * 1024);
        let at = u32_at(list, 16) as usize;
        assert_eq!(&bytes[at..at + 16], b"return addresses");
    }

    /// A PE32+ image at `base` whose debug directory points at a CodeView
    /// record `record`.
    fn image_with_codeview(memory: &mut dyn GuestMemory, base: u32, record: &[u8]) {
        let _ = memory.write_bytes(base, b"MZ");
        let _ = memory.write_u32(base + 0x3C, 0x80);
        let pe = base + 0x80;
        let _ = memory.write_bytes(pe, b"PE\0\0");
        let _ = memory.write_u32(pe + 8, 0x6512_3456); // TimeDateStamp
        let optional = pe + 24;
        let _ = memory.write_bytes(optional, &[0x0B, 0x02]);
        let _ = memory.write_u32(optional + 64, 0xBEEF); // CheckSum
        let _ = memory.write_u32(optional + 108, 16);
        // The debug directory (entry 6): one IMAGE_DEBUG_DIRECTORY at 0x400,
        // first a type it is not (POGO), then CodeView at 0x500.
        let _ = memory.write_u32(optional + 112 + 6 * 8, 0x400);
        let _ = memory.write_u32(optional + 112 + 6 * 8 + 4, 2 * 28);
        let _ = memory.write_u32(base + 0x400 + 12, 13);
        let _ = memory.write_u32(base + 0x400 + 16, 0x20);
        let _ = memory.write_u32(base + 0x400 + 20, 0x600);
        let _ = memory.write_u32(base + 0x41C + 12, DEBUG_CODEVIEW);
        let _ = memory.write_u32(base + 0x41C + 16, record.len() as u32);
        let _ = memory.write_u32(base + 0x41C + 20, 0x500);
        let _ = memory.write_bytes(base + 0x500, record);
    }

    fn rsds() -> Vec<u8> {
        let mut record = b"RSDS".to_vec();
        record.extend((1..=16).collect::<Vec<u8>>());
        record.extend_from_slice(&3u32.to_le_bytes());
        record.extend_from_slice(b"crash.pdb\0");
        record
    }

    #[test]
    fn a_module_s_codeview_record_comes_from_its_debug_directory() {
        let (_, mut memory) = crate::win32::nt6::testing::x64();
        image_with_codeview(&mut memory, 0x40_0000, &rsds());
        let mut modules = vec![Module::new(0x40_0000, 0x6000, "C:\\OTW\\CRASH.EXE".into())];
        stamp_modules(&mut memory, &mut modules);
        assert_eq!((modules[0].stamp, modules[0].checksum), (0x6512_3456, 0xBEEF));
        assert_eq!(modules[0].codeview, rsds());
        // In the dump: CvRecord points at it.
        let bytes = bytes(&Dump { x64: true, modules, ..Dump::default() });
        let list = stream(&bytes, MODULE_LIST);
        let (size, rva) = (u32_at(list, 4 + 76) as usize, u32_at(list, 4 + 80) as usize);
        assert_eq!(&bytes[rva..rva + size], &rsds()[..]);
        assert_eq!(rva % 4, 0);
        assert_eq!(&list[4 + 84..4 + 92], &[0; 8], "no misc record");
        // An image with no CodeView entry, or none at all: no record.
        let (_, mut memory) = crate::win32::nt6::testing::x64();
        image_with_codeview(&mut memory, 0x40_0000, b"XXXX0123456789abcdefghijklmn");
        let mut modules = vec![Module::new(0x40_0000, 0x6000, String::new()), Module::new(0x50_0000, 0x1000, String::new())];
        stamp_modules(&mut memory, &mut modules);
        assert!(modules.iter().all(|m| m.codeview.is_empty()));
        let list = super::bytes(&Dump { modules, ..Dump::default() });
        assert_eq!(u32_at(stream(&list, MODULE_LIST), 4 + 76), 0);
    }

    #[test]
    fn a_module_s_fixed_file_info_comes_from_its_version_resource() {
        let (_, mut memory) = crate::win32::nt6::testing::x64();
        let base = 0x40_0000;
        image_with_codeview(&mut memory, base, &rsds());
        // The resource directory (data directory 2) at 0x800: RT_VERSION
        // (16) / 1 / 0x409 -> its data at 0x900.
        let optional = base + 0x80 + 24;
        let _ = memory.write_u32(optional + 112 + 2 * 8, 0x800);
        let _ = memory.write_u32(optional + 112 + 2 * 8 + 4, 0x100);
        let root = base + 0x800;
        for (directory, id, value) in [(0, 16, 0x8000_0018u32), (0x18, 1, 0x8000_0030), (0x30, 0x409, 0x48)] {
            let _ = memory.write_bytes(root + directory + 14, &1u16.to_le_bytes());
            let _ = memory.write_u32(root + directory + 16, id);
            let _ = memory.write_u32(root + directory + 20, value);
        }
        let _ = memory.write_u32(root + 0x48, 0x900);
        let _ = memory.write_u32(root + 0x4C, 0x5C);
        // VS_VERSION_INFO: its header and key, then VS_FIXEDFILEINFO at 40.
        let mut info = vec![0u8; 0x5C];
        info[0..2].copy_from_slice(&0x5Cu16.to_le_bytes());
        info[2..4].copy_from_slice(&52u16.to_le_bytes());
        for (i, unit) in "VS_VERSION_INFO".encode_utf16().enumerate() {
            info[6 + 2 * i..8 + 2 * i].copy_from_slice(&unit.to_le_bytes());
        }
        let mut fixed = [0u8; 52];
        fixed[0..4].copy_from_slice(&0xFEEF_04BDu32.to_le_bytes());
        fixed[4..8].copy_from_slice(&0x1_0000u32.to_le_bytes());
        fixed[8..12].copy_from_slice(&0x0004_0001u32.to_le_bytes()); // 4.1
        fixed[12..16].copy_from_slice(&0x0002_0003u32.to_le_bytes()); // .2.3
        info[40..92].copy_from_slice(&fixed);
        let _ = memory.write_bytes(base + 0x900, &info);
        let mut modules = vec![Module::new(base as u64, 0x6000, "C:\\OTW\\CRASH.EXE".into()), Module::new(0x50_0000, 0x1000, String::new())];
        stamp_modules(&mut memory, &mut modules);
        assert_eq!(modules[0].version, Some(fixed));
        assert_eq!(modules[1].version, None);
        // In the module list, after the name's RVA.
        let bytes = bytes(&Dump { x64: true, modules, ..Dump::default() });
        let list = stream(&bytes, MODULE_LIST);
        assert_eq!(&list[4 + 24..4 + 76], &fixed[..]);
        assert_eq!(&list[4 + 108 + 24..4 + 108 + 76], &[0; 52][..]);
    }

    #[test]
    fn more_memory_goes_in_the_memory_list_without_overlaps() {
        let dump = Dump {
            x64: true,
            threads: vec![Thread { stack: Some((0x1000, vec![1; 0x100])), ..Thread::new(7) }],
            memory: vec![(0x40_1000, vec![2; 0x100]), (0x1080, vec![3; 0x10]), (0x40_1080, vec![4; 0x100]), (0x9000, vec![5; 8]), (0xA000, vec![])],
            ..Dump::default()
        };
        let bytes = bytes(&dump);
        let list = stream(&bytes, MEMORY_LIST);
        let ranges: Vec<(u64, u32, u8)> = (0..u32_at(list, 0) as usize)
            .map(|i| {
                let entry = &list[4 + 16 * i..];
                let rva = u32_at(entry, 12) as usize;
                (u64::from_le_bytes(entry[0..8].try_into().unwrap()), u32_at(entry, 8), bytes[rva])
            })
            .collect();
        // The stack first, then each range that overlaps none before it.
        assert_eq!(ranges, [(0x1000, 0x100, 1), (0x40_1000, 0x100, 2), (0x9000, 8, 5)]);
    }

    #[test]
    fn a_crash_dump_has_the_code_round_the_fault_and_registered_blocks() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        image_with_codeview(&mut memory, 0x40_0000, &rsds());
        ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "CRASH.EXE".into(), image_base: 0x40_0000, size: 0x6000, ..Default::default() });
        ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "KERNEL32.dll".into(), image_base: 0x7000_0000, size: 0x1000, ..Default::default() });
        ctx.shared.borrow_mut().program_path = b"C:\\OTW\\CRASH.EXE".to_vec();
        let _ = memory.write_bytes(0x40_10A1, &[0x89, 0x08]); // mov [rax], ecx
        let _ = memory.write_bytes(0xA_0000, b"registered");
        ctx.shared.borrow_mut().nt6.wer.blocks.push((0xA_0000, 0x10));
        let _ = memory.write_u32(0x2000, 0xC000_0005);
        let _ = memory.write_bytes(0x2010, &0x40_10A1u64.to_le_bytes());
        let _ = memory.write_bytes(0x3000 + 0x98, &0x8_0F00u64.to_le_bytes());
        let bytes = crash_dump(&ctx, &mut memory, 0x2000, 0x3000);
        let list = stream(&bytes, MEMORY_LIST);
        let starts: Vec<u64> = (0..u32_at(list, 0) as usize).map(|i| u64::from_le_bytes(list[4 + 16 * i..12 + 16 * i].try_into().unwrap())).collect();
        assert_eq!(starts, [0x8_0F00, 0x40_10A1 - 128, 0xA_0000]);
        let code = u32_at(list, 4 + 16 + 12) as usize;
        assert_eq!(&bytes[code + 128..code + 130], &[0x89, 0x08]);
        // The modules' paths: the program's own, the system's.
        let modules = stream(&bytes, MODULE_LIST);
        assert_eq!(string_at(&bytes, u32_at(modules, 4 + 20)), "C:\\OTW\\CRASH.EXE");
        assert_eq!(string_at(&bytes, u32_at(modules, 4 + 108 + 20)), "C:\\Windows\\System32\\KERNEL32.dll");
        assert_ne!(u32_at(modules, 4 + 76), 0, "CRASH.EXE's CodeView record");
        // A context with no flags says what it holds.
        let exception = stream(&bytes, EXCEPTION);
        let context = u32_at(exception, 164) as usize;
        assert_eq!(u32_at(&bytes, context + 0x30), 0x10_000F);
    }

    #[test]
    fn every_thread_has_its_own_context_and_stack_in_the_list_and_the_memory() {
        let mut record = [0u8; 152];
        record[0..4].copy_from_slice(&0xC000_0005u32.to_le_bytes());
        let dump = Dump {
            x64: true,
            threads: vec![
                Thread { stack: Some((0x8_0000, vec![1; 0x100])), ..Thread::new(1) },
                Thread { context: vec![0xBB; 0x4D0], stack: Some((0x9_0000, vec![2; 0x200])), ..Thread::new(2) },
                // A stack over the first one's: not given twice.
                Thread { context: vec![0xCC; 0x4D0], stack: Some((0x8_0080, vec![3; 0x100])), ..Thread::new(3) },
                Thread::new(4),
            ],
            exception: Some((1, record, vec![0xAA; 0x4D0])),
            ..Dump::default()
        };
        let bytes = bytes(&dump);
        let threads = stream(&bytes, THREAD_LIST);
        assert_eq!(u32_at(threads, 0), 4);
        let entry = |i: usize| &threads[4 + 48 * i..4 + 48 * (i + 1)];
        let context = |i: usize| {
            let (size, at) = (u32_at(entry(i), 40) as usize, u32_at(entry(i), 44) as usize);
            &bytes[at..at + size]
        };
        // The exception's thread has the exception's context, the same
        // the exception stream points at.
        assert_eq!(context(0), &[0xAA; 0x4D0][..]);
        assert_eq!(u32_at(entry(0), 44), u32_at(stream(&bytes, EXCEPTION), 164));
        assert_eq!(context(1), &[0xBB; 0x4D0][..]);
        assert_eq!(context(2), &[0xCC; 0x4D0][..]);
        assert_eq!(&entry(3)[24..48], &[0; 24]);
        // Stacks: 1's and 2's; 3's overlapped 1's.
        let stack = |i: usize| (u64::from_le_bytes(entry(i)[24..32].try_into().unwrap()), u32_at(entry(i), 32));
        assert_eq!([stack(0), stack(1), stack(2)], [(0x8_0000, 0x100), (0x9_0000, 0x200), (0, 0)]);
        let at = u32_at(entry(1), 36) as usize;
        assert_eq!(&bytes[at..at + 0x200], &[2; 0x200][..]);
        let list = stream(&bytes, MEMORY_LIST);
        let starts: Vec<u64> = (0..u32_at(list, 0) as usize).map(|i| u64::from_le_bytes(list[4 + 16 * i..12 + 16 * i].try_into().unwrap())).collect();
        assert_eq!(starts, [0x8_0000, 0x9_0000]);
    }

    /// A view whose other threads are off the CPU: thread 2 waiting in a
    /// call with these registers, thread 3 that cannot be read.
    struct Threads<'a> {
        inner: &'a mut dyn GuestMemory,
        x64: bool,
    }

    impl GuestMemory for Threads<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.inner.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.inner.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.inner.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            if self.x64 { 8 } else { 4 }
        }
        fn current_thread(&self) -> u32 {
            1
        }
        fn current_tib(&self) -> u32 {
            0x7_0000
        }
        fn thread_teb(&self, id: u32) -> Option<u64> {
            (id == 2).then_some(0x7_1000)
        }
        fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
            (id == 2).then(|| {
                let mut full = FullRegisters { rip: 0x40_1234, eflags: 0x246, ..FullRegisters::default() };
                full.gpr = [10, 11, 12, 13, 0x9_0F00, 15, 16, 17, 0, 0, 0, 0, 0, 0, 0, 0];
                full
            })
        }
    }

    #[test]
    fn a_crash_dump_has_every_thread_s_context_and_its_stack_up_to_its_base() {
        for x64 in [true, false] {
            let (ctx, mut inner) = crate::win32::nt6::testing::x64();
            ctx.shared.borrow_mut().main_thread = 1;
            for id in [2, 3] {
                crate::win32::sync::new_thread_handle(&ctx, id);
            }
            // Thread 2's TEB says its stack ends at 0x9_1000: 0x100 bytes
            // above its stack pointer.
            let wide = x64;
            if wide {
                let _ = inner.write_bytes(0x7_1008, &0x9_1000u64.to_le_bytes());
            } else {
                let _ = inner.write_u32(0x7_1004, 0x9_1000);
            }
            let _ = inner.write_bytes(0x9_0F00, b"thread 2's frames");
            // The faulting thread's exception.
            let _ = inner.write_u32(0x2000, 0xC000_0005);
            if x64 {
                let _ = inner.write_bytes(0x3000 + 0x98, &0x8_0F00u64.to_le_bytes());
            } else {
                let _ = inner.write_u32(0x3000 + 0xC4, 0x8_0F00);
            }
            let mut memory = Threads { inner: &mut inner, x64 };
            let bytes = crash_dump(&ctx, &mut memory, 0x2000, 0x3000);
            // (Taking turns: none was suspended for it.)
            assert!(!crate::kernel::suspend::asked(2) && !crate::kernel::suspend::asked(3));
            let threads = stream(&bytes, THREAD_LIST);
            assert_eq!(u32_at(threads, 0), 3);
            let entry = |i: usize| &threads[4 + 48 * i..4 + 48 * (i + 1)];
            let ids: Vec<u32> = (0..3).map(|i| u32_at(entry(i), 0)).collect();
            assert_eq!(ids, [1, 2, 3]);
            assert_eq!(u64::from_le_bytes(entry(1)[16..24].try_into().unwrap()), 0x7_1000, "its TEB");
            // Thread 2: its registers in its processor's CONTEXT.
            let (size, at) = (u32_at(entry(1), 40) as usize, u32_at(entry(1), 44) as usize);
            let context = &bytes[at..at + size];
            if x64 {
                assert_eq!(size, 0x4D0);
                assert_eq!(u32_at(context, 0x30), 0x10_000F);
                assert_eq!(u64::from_le_bytes(context[0x98..0xA0].try_into().unwrap()), 0x9_0F00);
                assert_eq!(u64::from_le_bytes(context[0xF8..0x100].try_into().unwrap()), 0x40_1234);
                assert_eq!(u64::from_le_bytes(context[0x78..0x80].try_into().unwrap()), 10);
            } else {
                assert_eq!(size, 0x2CC);
                assert_eq!(u32_at(context, 0), 0x1_0007);
                assert_eq!((u32_at(context, 0xB0), u32_at(context, 0xAC), u32_at(context, 0x9C)), (10, 11, 17));
                assert_eq!((u32_at(context, 0xB8), u32_at(context, 0xC4), u32_at(context, 0xC0)), (0x40_1234, 0x9_0F00, 0x246));
                assert_eq!((u32_at(context, 0xBC), u32_at(context, 0x90)), (0x23, 0x53));
            }
            // Its stack: from its pointer to its base.
            assert_eq!((u64::from_le_bytes(entry(1)[24..32].try_into().unwrap()), u32_at(entry(1), 32)), (0x9_0F00, 0x100));
            let at = u32_at(entry(1), 36) as usize;
            assert_eq!(&bytes[at..at + 17], b"thread 2's frames");
            // The faulting thread's stack (no base in its TEB: 64 KiB),
            // and thread 3, which could not be read: no context, no stack.
            assert_eq!((u64::from_le_bytes(entry(0)[24..32].try_into().unwrap()), u32_at(entry(0), 32)), (0x8_0F00, 64 * 1024));
            assert_eq!(&entry(2)[24..48], &[0; 24]);
            let list = stream(&bytes, MEMORY_LIST);
            let starts: Vec<u64> = (0..u32_at(list, 0) as usize).map(|i| u64::from_le_bytes(list[4 + 16 * i..12 + 16 * i].try_into().unwrap())).collect();
            assert!(starts.starts_with(&[0x8_0F00, 0x9_0F00]), "{starts:x?}");
        }
    }

    /// An x86 or x64 process on the aarch64 kernel (#1341): its threads
    /// run under the interpreter on CPUs of their own, the view is not
    /// ARM64's, and a thread asked to stop parks the interpreter's
    /// registers as the runner does (`hold_if_suspended`), read back from
    /// `suspend` (`Runner::thread_registers`).
    struct Interpreted<'a> {
        inner: &'a mut dyn GuestMemory,
        x64: bool,
        /// Thread `SPINNER`'s CPU, spinning in its own code.
        spinner: crate::kernel::x86emu::Cpu,
    }

    const SPINNER: u32 = 0x1341_0002;

    impl GuestMemory for Interpreted<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.inner.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.inner.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.inner.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            if self.x64 { 8 } else { 4 }
        }
        fn current_thread(&self) -> u32 {
            1
        }
        fn current_tib(&self) -> u32 {
            0x7_0000
        }
        fn thread_teb(&self, id: u32) -> Option<u64> {
            (id == SPINNER).then_some(0x7_1000)
        }
        fn others_running(&self) -> bool {
            true
        }
        fn kick_thread(&mut self, id: u32) {
            if id == SPINNER && crate::kernel::suspend::asked(id) {
                crate::kernel::suspend::park(id, crate::kernel::x86guest::cpu_registers(&self.spinner), false);
            }
        }
        fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
            crate::kernel::suspend::parked(id).map(|parked| parked.registers)
        }
    }

    /// CRASH32.EXE and CRASH.EXE (x64) on the aarch64 kernel (#1341):
    /// the dump is of the program's own processor (0, 9), the faulting
    /// thread's exception record and CONTEXT as the kernel raised them
    /// from the interpreter's registers, and the thread spinning on a CPU
    /// of its own is suspended for the dump and in it with its x86 or
    /// AMD64 CONTEXT and its stack, then let go.
    #[test]
    fn an_x86_or_x64_process_under_the_interpreter_on_arm64_dumps_its_own_processor_s_contexts() {
        use crate::kernel::x86emu::{reg, Cpu, Mode};
        for x64 in [false, true] {
            let (ctx, mut inner) = crate::win32::nt6::testing::x64();
            ctx.shared.borrow_mut().main_thread = 1;
            crate::win32::sync::new_thread_handle(&ctx, SPINNER);
            let cpu = |rip: u64, sp: u64| {
                let mut cpu = Cpu::new();
                if x64 {
                    cpu.mode = Mode::Long64;
                }
                // (A 32-bit thread's upper halves are not its own.)
                let junk = if x64 { 0 } else { 0xDEAD_0000_0000_0000 };
                for (index, value) in cpu.gpr.iter_mut().enumerate() {
                    *value = junk | (index as u64 + 1);
                }
                cpu.gpr[reg::ESP] = junk | sp;
                cpu.gpr[reg::EAX] = 0x10;
                cpu.rip = rip;
                cpu.eflags = 0x246;
                cpu
            };
            let (fault_sp, spin_sp) = if x64 { (0x1F_FDF0u64, 0x100F_FF80u64) } else { (0x1F_FEC4, 0x100F_FFE0) };
            let faulting = cpu(0x40_12F9, fault_sp);
            let spinner = cpu(0x40_1230, spin_sp);
            // The spinner's TEB: its stack ends at 0x1010_0000.
            if x64 {
                let _ = inner.write_bytes(0x7_1008, &0x1010_0000u64.to_le_bytes());
            } else {
                let _ = inner.write_u32(0x7_1004, 0x1010_0000);
            }
            let _ = inner.write_bytes(spin_sp as u32, b"spinner's frame");
            // The access violation as the kernel raises it (x86.rs `raise`).
            let (code, params) = crate::kernel::abi32::exception_for(crate::kernel::abi32::vector::PAGE, 2, 0x10);
            let full = crate::kernel::x86guest::cpu_registers(&faulting);
            let (record, context) = if x64 {
                let (rsp, record, context, frame) = crate::kernel::abi64::dispatch_frame(code, full.rip, &params, &full);
                let _ = inner.write_bytes(rsp as u32, &frame);
                (record as u32, context as u32)
            } else {
                let r = |index: usize| full.gpr[index] as u32;
                let registers = crate::kernel::abi32::Context32 {
                    eax: r(reg::EAX),
                    ecx: r(reg::ECX),
                    edx: r(reg::EDX),
                    ebx: r(reg::EBX),
                    esp: r(reg::ESP),
                    ebp: r(reg::EBP),
                    esi: r(reg::ESI),
                    edi: r(reg::EDI),
                    eip: full.rip as u32,
                    eflags: full.eflags as u32,
                    cs: crate::kernel::abi32::CODE_SELECTOR,
                    ss: crate::kernel::abi32::DATA_SELECTOR,
                };
                let (base, frame) = crate::kernel::abi32::dispatch_frame(code, full.rip as u32, &params, &registers);
                let _ = inner.write_bytes(base, &frame);
                (base + 12, base + 12 + crate::kernel::eh::RECORD_SIZE)
            };
            let mut memory = Interpreted { inner: &mut inner, x64, spinner };
            let bytes = crash_dump(&ctx, &mut memory, record, context);
            // Let go after it (its registers stay parked until it goes on).
            assert_eq!(crate::kernel::suspend::count(SPINNER), 0, "x64 {x64}");
            crate::kernel::suspend::forget(SPINNER);

            let system = stream(&bytes, SYSTEM_INFO);
            assert_eq!(u16::from_le_bytes([system[0], system[1]]), if x64 { 9 } else { 0 });
            // Per processor: CONTEXT size, ContextFlags (where, its kind),
            // the stack and instruction pointers.
            let (size, flags_at, kind, sp_at, ip_at) = if x64 { (0x4D0, 0x30, 0x10_0000, 0x98, 0xF8) } else { (0x2CC, 0, 0x1_0000, 0xC4, 0xB8) };
            let value = |at: usize| if x64 { u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) } else { u32_at(&bytes, at) as u64 };
            let exception = stream(&bytes, EXCEPTION);
            assert_eq!((u32_at(exception, 0), u32_at(exception, 8)), (1, 0xC000_0005));
            assert_eq!(u64::from_le_bytes(exception[8 + 16..8 + 24].try_into().unwrap()), 0x40_12F9);
            assert_eq!(u64::from_le_bytes(exception[8 + 40..8 + 48].try_into().unwrap()), 0x10, "the address it wrote");
            let (context_size, at) = (u32_at(exception, 160) as usize, u32_at(exception, 164) as usize);
            assert_eq!(context_size, size);
            assert_ne!(u32_at(&bytes, at + flags_at) & kind, 0);
            assert_eq!((value(at + ip_at), value(at + sp_at)), (0x40_12F9, fault_sp));
            assert_eq!(value(at + if x64 { 0x78 } else { 0xB0 }), 0x10, "Rax / Eax");

            let threads = stream(&bytes, THREAD_LIST);
            assert_eq!(u32_at(threads, 0), 2);
            let entry = |i: usize| &threads[4 + 48 * i..4 + 48 * (i + 1)];
            assert_eq!((u32_at(entry(0), 0), u32_at(entry(1), 0)), (1, SPINNER));
            // The faulting thread: the exception's context, its stack from
            // the pointer in it.
            assert_eq!(u32_at(entry(0), 44) as usize, at);
            assert_eq!(u64::from_le_bytes(entry(0)[24..32].try_into().unwrap()), fault_sp);
            // The spinner: its processor's CONTEXT from the interpreter's
            // registers, its stack from its pointer up to its TEB's base.
            let (spin_size, spin_at) = (u32_at(entry(1), 40) as usize, u32_at(entry(1), 44) as usize);
            assert_eq!(spin_size, size);
            assert_ne!(u32_at(&bytes, spin_at + flags_at) & kind, 0);
            assert_eq!((value(spin_at + ip_at), value(spin_at + sp_at)), (0x40_1230, spin_sp));
            let stack = (u64::from_le_bytes(entry(1)[24..32].try_into().unwrap()), u32_at(entry(1), 32) as u64);
            assert_eq!(stack, (spin_sp, 0x1010_0000 - spin_sp));
            let frame = u32_at(entry(1), 36) as usize;
            assert_eq!(&bytes[frame..frame + 15], b"spinner's frame");
        }
    }

    #[test]
    fn get_thread_context_gives_another_thread_s_registers_with_the_caller_s_flags() {
        let (ctx, mut inner) = crate::win32::nt6::testing::x64();
        let _ = inner.write_bytes(0x5000, &[0xEE; 0x4D0]);
        let mut memory = Threads { inner: &mut inner, x64: true };
        let _ = memory.write_u32(0x5000 + 0x30, 0x10_0001); // CONTEXT_CONTROL
        assert!(thread_context(&ctx, &mut memory, 2, 0x5000));
        assert_eq!(memory.read_u32(0x5000 + 0x30), Some(0x10_0001));
        assert_eq!(memory.read_u64(0x5000 + 0xF8), Some(0x40_1234));
        assert_eq!(memory.read_u64(0x5000 + 0x98), Some(0x9_0F00));
        // Only the parts asked for, as on Windows (#642): not Rax.
        assert_eq!(memory.read_u64(0x5000 + 0x78), Some(0xEEEE_EEEE_EEEE_EEEE));
        // A thread that cannot be read; the caller's own with no runner.
        assert!(!thread_context(&ctx, &mut memory, 3, 0x5000));
        assert!(!thread_context(&ctx, &mut memory, 1, 0x5000));
        // 32-bit: CONTEXT_INTEGER writes Eax, not Eip, nor the extended
        // registers; ContextFlags keep the caller's.
        let (ctx, mut inner) = crate::win32::nt6::testing::x64();
        let _ = inner.write_bytes(0x6000, &[0xEE; 0x2CC]);
        let mut memory = Threads { inner: &mut inner, x64: false };
        let _ = memory.write_u32(0x6000, 0x1_0002); // CONTEXT_INTEGER
        assert!(thread_context(&ctx, &mut memory, 2, 0x6000));
        assert_eq!(memory.read_u32(0x6000), Some(0x1_0002));
        assert_eq!((memory.read_u32(0x6000 + 0xB0), memory.read_u32(0x6000 + 0xB8)), (Some(10), Some(0xEEEE_EEEE)));
        assert_eq!(memory.read_u32(0x6000 + 0xCC), Some(0xEEEE_EEEE));
        // ContextFlags without the processor's bit get it.
        let _ = memory.write_u32(0x6000, 0x1);
        assert!(thread_context(&ctx, &mut memory, 2, 0x6000));
        assert_eq!((memory.read_u32(0x6000), memory.read_u32(0x6000 + 0xB8)), (Some(0x1_0001), Some(0x40_1234)));
    }

    #[test]
    fn get_thread_context_writes_the_parts_windows_writes_for_each_flag() {
        // scripts/windows-oracle/susp642.c: for each ContextFlags, which
        // fields of the CONTEXT GetThreadContext wrote (x64, x86).
        let field = |x64: bool, name: &str| -> usize {
            match (x64, name) {
                (true, "pc") => 0xF8,
                (true, "sp") => 0x98,
                (true, "rax") => 0x78,
                (true, "rbx") => 0x90,
                (true, "cs") => 0x38,
                (true, "ds") => 0x3A,
                (true, "eflags") => 0x44,
                (true, "mxcsr") => 0x34,
                (true, "xmm0") => 0x1A0,
                (false, "pc") => 0xB8,
                (false, "sp") => 0xC4,
                (false, "eax") => 0xB0,
                (false, "ebx") => 0xA4,
                (false, "cs") => 0xBC,
                (false, "ds") => 0x98,
                (false, "eflags") => 0xC0,
                (false, "float") => 0x1C,
                (false, "ext") => 0xCC,
                _ => panic!("{name}"),
            }
        };
        let mut x64 = true;
        let mut lines = 0;
        for line in include_str!("../testdata/susp642-windows.txt").lines() {
            if let Some(arch) = line.strip_prefix("arch ") {
                x64 = arch == "x64";
            }
            let Some(rest) = line.strip_prefix("get ").filter(|_| line.contains(" flags 0x")) else { continue };
            let part = rest.split(" -> ").next().unwrap();
            let asked = match part {
                "CONTROL" => 1,
                "INTEGER" => 2,
                "SEGMENTS" => 4,
                "FLOATING_POINT" => 8,
                "FULL" if x64 => 0xB,
                "FULL" => 7,
                "ALL" if x64 => 0x1F,
                "ALL" => 0x3F,
                "EXTENDED_REGISTERS" => 0x20,
                _ => 0,
            } | if part.ends_with(" only") { context_kind(x64, false) } else { 0 };
            let words: Vec<&str> = rest.split_whitespace().collect();
            let flags = words.iter().position(|w| *w == "flags").map(|at| u32::from_str_radix(&words[at + 1][2..], 16).unwrap()).unwrap();
            assert_eq!(asked | context_kind(x64, false), flags, "{line}");
            let parts = context_parts(asked, x64, false);
            for pair in words.windows(2).skip_while(|w| w[0] != "flags").skip(2).step_by(2) {
                let at = field(x64, pair[0]);
                let written = parts.iter().any(|&(from, to)| (from..to).contains(&at));
                assert_eq!(written, pair[1] == "written", "{line}: {}", pair[0]);
            }
            lines += 1;
        }
        assert_eq!(lines, 17);
    }

    #[test]
    fn set_thread_context_changes_the_parts_its_flags_name_and_no_selectors() {
        let mut registers = FullRegisters::default();
        registers.gpr = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        registers.rip = 0x40_1000;
        registers.eflags = 0x246;
        registers.mxcsr = 0x1F80;
        for (x64, arm64) in [(true, false), (false, false), (true, true)] {
            if arm64 {
                registers.arm64_pc = 0x40_1000;
            }
            let mut given = full_context(&registers, x64, arm64);
            // Another PC (CONTROL) and first integer register (INTEGER).
            let (pc_at, first_at, wide) = if arm64 { (0x108, 0x8, true) } else if x64 { (0xF8, 0x78, true) } else { (0xB8, 0xB0, false) };
            let put = |given: &mut Vec<u8>, at: usize, value: u64| {
                if wide { given[at..at + 8].copy_from_slice(&value.to_le_bytes()) } else { given[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes()) }
            };
            put(&mut given, pc_at, 0x40_2000);
            put(&mut given, first_at, 0x77);
            let pc = |full: &FullRegisters| if arm64 { full.arm64_pc } else { full.rip };
            let first = |full: &FullRegisters| if arm64 { full.arm64_x[0] } else { full.gpr[0] };
            // CONTROL only: the PC moves, the integer register stays.
            let merged = merged_context(&registers, &given, &settable_parts(1, x64, arm64), x64, arm64);
            assert_eq!((pc(&merged), first(&merged)), (0x40_2000, first(&registers)), "{x64} {arm64}");
            // INTEGER only: the other way round (Windows: TRUE, PC kept).
            let merged = merged_context(&registers, &given, &settable_parts(2, x64, arm64), x64, arm64);
            assert_eq!((pc(&merged), first(&merged)), (0x40_1000, 0x77), "{x64} {arm64}");
            // No parts: nothing.
            let merged = merged_context(&registers, &given, &settable_parts(0, x64, arm64), x64, arm64);
            assert_eq!((pc(&merged), first(&merged)), (0x40_1000, first(&registers)));
        }
        // Not the segment selectors in CONTROL, nor the segment and debug
        // registers (kept by thread, #1106); x86's FloatSave and
        // ExtendedRegisters.
        assert_eq!(settable_parts(0x1F, true, false), [(0x44, 0x48), (0x98, 0xA0), (0xF8, 0x100), (0x78, 0x98), (0xA0, 0xF8), (0x34, 0x38), (0x100, 0x300)]);
        assert_eq!(settable_parts(0x3F, false, false), [(0xB4, 0xBC), (0xC0, 0xC8), (0x9C, 0xB4), (0x1C, 0x8C), (0xCC, 0x2CC)]);
    }

    #[test]
    fn a_context_s_flags_name_its_processor() {
        let mut amd64 = vec![0u8; 0x4D0];
        mark_context(&mut amd64, true, false);
        assert_eq!(u32_at(&amd64, 0x30), 0x10_000F);
        let mut x86 = vec![0u8; 0x2CC];
        mark_context(&mut x86, false, false);
        assert_eq!(u32_at(&x86, 0), 0x1_000F);
        let mut arm64 = vec![0u8; 0x390];
        mark_context(&mut arm64, true, true);
        assert_eq!(u32_at(&arm64, 0), 0x40_0007);
        // Flags already there stay.
        let mut given = vec![0u8; 0x4D0];
        given[0x30..0x34].copy_from_slice(&0x10_0003u32.to_le_bytes());
        mark_context(&mut given, true, false);
        assert_eq!(u32_at(&given, 0x30), 0x10_0003);
    }

    #[test]
    fn a_32_bit_exception_record_is_widened() {
        let (_, mut memory) = crate::win32::nt6::testing::x64();
        let _ = memory.write_u32(0x1000, 0x2000);
        let _ = memory.write_u32(0x1004, 0x3000);
        for (index, value) in [0x8000_0003u32, 1, 0, 0x40_1234, 2, 7, 8].iter().enumerate() {
            let _ = memory.write_u32(0x2000 + 4 * index as u32, *value);
        }
        // CONTEXT: flags with CONTEXT_EXTENDED_REGISTERS, Esp, and
        // ExtendedRegisters (#2861).
        let _ = memory.write_u32(0x3000, 0x1_003F);
        let _ = memory.write_u32(0x3000 + 0xC4, 0x1F_FE00);
        let _ = memory.write_bytes(0x3000 + 0xCC, &[0xEE; 16]);
        let (record, context) = exception_of(&mut memory, 0x1000, false).unwrap();
        assert_eq!(context.len(), 0x2CC);
        assert_eq!(u32_at(&context, 0), 0x1_003F);
        assert_eq!(u32_at(&context, 0xC4), 0x1F_FE00);
        assert_eq!(&context[0xCC..0xDC], &[0xEE; 16][..]);
        assert_eq!(&context[0xDC..], &[0; 0x1F0][..]);
        assert_eq!(u32_at(&record, 0), 0x8000_0003);
        assert_eq!(u64::from_le_bytes(record[16..24].try_into().unwrap()), 0x40_1234);
        assert_eq!(u32_at(&record, 24), 2);
        assert_eq!(u64::from_le_bytes(record[32..40].try_into().unwrap()), 7);
        assert_eq!(u64::from_le_bytes(record[40..48].try_into().unwrap()), 8);
    }
}

#[cfg(test)]
#[path = "minidump_extregs_tests.rs"]
mod extregs_tests;
