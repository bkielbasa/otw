//! DBGHELP's `MiniDumpWriteDump`: a minidump of a process, written to a
//! file, as crash reporters (Breakpad, in Firefox) make one.
//!
//! The dump has the streams a reader needs to make sense of a crash: the
//! system (processor, Windows version), the process (its id and start),
//! its threads, its modules (where each image is, its time stamp and
//! path), the exception with its thread's context when one is given, and
//! the caller's own streams. Threads' stacks and contexts other than the
//! exception's, memory ranges and handle data are not in it (what
//! MiniDumpNormal leaves out too, apart from the stacks), and a callback
//! is not asked what to add.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{alloc, fail, own_process, win32};
use crate::win32::{ApiContext, GuestMemory};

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
    /// Thread ids, and the TEB of the one known.
    pub threads: Vec<(u32, u64)>,
    /// Base, size, time stamp, checksum, path.
    pub modules: Vec<(u64, u32, u32, u32, String)>,
    /// The exception: its thread, its record (as MINIDUMP_EXCEPTION) and
    /// its context.
    pub exception: Option<(u32, [u8; 152], Vec<u8>)>,
    /// The caller's streams: type and contents.
    pub user: Vec<(u32, Vec<u8>)>,
    /// An ARM64 process (the system's processor then is ARM64).
    pub arm64: bool,
    /// A thread's stack memory: the thread, where it starts, its bytes
    /// (the faulting thread's, in a crash dump: a debugger walks it).
    pub stack: Option<(u32, u64, Vec<u8>)>,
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

    // MINIDUMP_THREAD_LIST: no stacks; the exception's thread has its
    // context.
    let mut threads = (dump.threads.len() as u32).to_le_bytes().to_vec();
    let context = dump.exception.as_ref().map(|(thread, _, context)| {
        while tail.len() % 16 != 0 {
            tail.push(0);
        }
        let at = tail.len();
        tail.extend_from_slice(context);
        (*thread, at, context.len())
    });
    let stack = dump.stack.as_ref().map(|(thread, start, data)| {
        while tail.len() % 16 != 0 {
            tail.push(0);
        }
        let at = tail.len();
        tail.extend_from_slice(data);
        (*thread, *start, at, data.len())
    });
    for &(id, teb) in &dump.threads {
        threads.extend_from_slice(&id.to_le_bytes());
        threads.extend_from_slice(&[0; 8]); // suspend count, priority class
        threads.extend_from_slice(&0u32.to_le_bytes()); // priority
        threads.extend_from_slice(&teb.to_le_bytes());
        // Its stack (MINIDUMP_MEMORY_DESCRIPTOR), if the dump has it.
        match stack {
            Some((thread, start, at, size)) if thread == id => {
                threads.extend_from_slice(&start.to_le_bytes());
                threads.extend_from_slice(&(size as u32).to_le_bytes());
                fixups.push((streams.len(), threads.len(), at));
                threads.extend_from_slice(&0u32.to_le_bytes());
            }
            _ => threads.extend_from_slice(&[0; 16]),
        }
        match context {
            Some((thread, at, size)) if thread == id => {
                threads.extend_from_slice(&(size as u32).to_le_bytes());
                fixups.push((streams.len(), threads.len(), at));
                threads.extend_from_slice(&0u32.to_le_bytes());
            }
            _ => threads.extend_from_slice(&[0; 8]),
        }
    }
    streams.push((THREAD_LIST, threads));

    // MINIDUMP_MEMORY_LIST: the stack again, where debuggers read memory.
    if let Some((_, start, at, size)) = stack {
        let mut memory = 1u32.to_le_bytes().to_vec();
        memory.extend_from_slice(&start.to_le_bytes());
        memory.extend_from_slice(&(size as u32).to_le_bytes());
        fixups.push((streams.len(), memory.len(), at));
        memory.extend_from_slice(&0u32.to_le_bytes());
        streams.push((MEMORY_LIST, memory));
    }

    // MINIDUMP_MODULE_LIST.
    let mut modules = (dump.modules.len() as u32).to_le_bytes().to_vec();
    for (base, size, stamp, checksum, path) in &dump.modules {
        modules.extend_from_slice(&base.to_le_bytes());
        for value in [*size, *checksum, *stamp] {
            modules.extend_from_slice(&value.to_le_bytes());
        }
        let name = string(&mut tail, path);
        fixups.push((streams.len(), modules.len(), name));
        modules.extend_from_slice(&0u32.to_le_bytes());
        modules.extend_from_slice(&[0; 52]); // VS_FIXEDFILEINFO
        modules.extend_from_slice(&[0; 16]); // CodeView and misc records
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
    dump.threads = match &info {
        Some(info) if !info.threads.is_empty() => info.threads.iter().map(|&t| (t, 0)).collect(),
        _ => vec![(current, 0)],
    };
    if pid == me {
        let teb = memory.current_tib() as u64;
        for thread in &mut dump.threads {
            if thread.0 == current {
                thread.1 = teb;
            }
        }
    }
    dump.modules = match &info {
        Some(info) if !info.modules.is_empty() => info.modules.iter().map(|m| (m.base, m.size, 0, 0, m.path.clone())).collect(),
        _ if pid == me => ctx.modules.borrow().iter().map(|m| (m.image_base as u64, m.size, 0, 0, m.name.clone())).collect(),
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
    dump.threads = match &info {
        Some(info) if !info.threads.is_empty() => info.threads.iter().map(|&t| (t, 0)).collect(),
        _ => vec![(current, 0)],
    };
    if !dump.threads.iter().any(|t| t.0 == current) {
        dump.threads.push((current, 0));
    }
    let teb = memory.current_tib() as u64;
    for thread in &mut dump.threads {
        if thread.0 == current {
            thread.1 = teb;
        }
    }
    dump.modules = ctx.modules.borrow().iter().map(|m| (m.image_base as u64, m.size, 0, 0, m.name.clone())).collect();
    stamp_modules(memory, &mut dump.modules);
    let Some((record_bytes, context_bytes)) = exception_from(memory, record, context, x64, arm64) else {
        return bytes(&dump);
    };
    // The stack pointer in the context: CONTEXT.Rsp, Sp (ARM64), Esp.
    let sp_at = if arm64 { 0x100 } else if x64 { 0x98 } else { 0xC4 };
    let sp = context_bytes.get(sp_at..sp_at + if x64 { 8 } else { 4 }).map_or(0, |b| b.iter().rev().fold(0u64, |v, &byte| v << 8 | byte as u64));
    dump.exception = Some((current, record_bytes, context_bytes));
    let stack = read_stack(memory, sp, 64 * 1024);
    if !stack.is_empty() {
        dump.stack = Some((current, sp, stack));
    }
    bytes(&dump)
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

/// Time stamps and checksums from the modules' headers.
fn stamp_modules(memory: &mut dyn GuestMemory, modules: &mut [(u64, u32, u32, u32, String)]) {
    for module in modules {
        let base = module.0 as u32;
        if module.0 >> 32 != 0 || memory.read_bytes(base, 2).as_deref() != Some(b"MZ") {
            continue;
        }
        let pe = base + memory.read_u32(base + 0x3C).unwrap_or(0);
        module.2 = memory.read_u32(pe + 8).unwrap_or(0);
        module.3 = memory.read_u32(pe + 0x58).unwrap_or(0);
    }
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
        Some((out, memory.read_bytes(context, 0x2CC)?))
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
            threads: vec![(1, 0x7FFD_0000), (2, 0)],
            modules: vec![(0x40_0000, 0x10_0000, 0x6000_0000, 0x1234, "C:\\Program Files\\Mozilla Firefox\\firefox.exe".into())],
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
        let dump = Dump { x64: true, threads: vec![(1, 0), (7, 0x7FFD_0000)], stack: Some((7, 0x7FF0_0100, vec![0xCD; 0x300])), ..Dump::default() };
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
        ctx.shared.borrow_mut().pid = 0x1234;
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
        assert_eq!(u32_at(misc, 8), 0x1234);
        let list = stream(&bytes, MEMORY_LIST);
        assert_eq!(u64::from_le_bytes(list[4..12].try_into().unwrap()), 0x8_0F00);
        // Up to 64 KiB, page by page from the pointer.
        assert_eq!(u32_at(list, 12), 64 * 1024);
        let at = u32_at(list, 16) as usize;
        assert_eq!(&bytes[at..at + 16], b"return addresses");
    }

    #[test]
    fn a_32_bit_exception_record_is_widened() {
        let (_, mut memory) = crate::win32::nt6::testing::x64();
        let _ = memory.write_u32(0x1000, 0x2000);
        let _ = memory.write_u32(0x1004, 0x3000);
        for (index, value) in [0x8000_0003u32, 1, 0, 0x40_1234, 2, 7, 8].iter().enumerate() {
            let _ = memory.write_u32(0x2000 + 4 * index as u32, *value);
        }
        let (record, context) = exception_of(&mut memory, 0x1000, false).unwrap();
        assert_eq!(context.len(), 0x2CC);
        assert_eq!(u32_at(&record, 0), 0x8000_0003);
        assert_eq!(u64::from_le_bytes(record[16..24].try_into().unwrap()), 0x40_1234);
        assert_eq!(u32_at(&record, 24), 2);
        assert_eq!(u64::from_le_bytes(record[32..40].try_into().unwrap()), 7);
        assert_eq!(u64::from_le_bytes(record[40..48].try_into().unwrap()), 8);
    }
}
