//! CABINET.DLL's File Decompression Interface (FDI): programs extract
//! cabinets through callbacks of their own: they open, read and seek the
//! cabinet (WiX's Burn reads one embedded in its own executable this way),
//! are told about each file and say where it goes, and write and close
//! what comes out.
//!
//! The cabinet is read through the program's callbacks into memory and
//! decompressed by [`cab`] (stored, MSZIP, LZX), a folder at a time.
//!
//! `FDICopy` is a [`Job`] (see `jobs`): its callbacks may wait for other
//! threads (Burn's hands each file to its main thread and waits for an
//! answer). Everything here is `cdecl`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{
    cab::{self, CabError, CabSet},
    jobs::{self, Action},
    ApiContext, ApiOutcome, GuestMemory,
};

/// FDIERROR codes.
const CABINET_NOT_FOUND: u32 = 1;
const NOT_A_CABINET: u32 = 2;
const CORRUPT_CABINET: u32 = 4;
const TARGET_FILE: u32 = 8;
const USER_ABORT: u32 = 11;

/// FDINOTIFICATIONTYPE.
const CABINET_INFO: u32 = 0;
const COPY_FILE: u32 = 2;
const CLOSE_FILE_INFO: u32 = 3;

/// The size of the buffer data goes through.
const CHUNK: u32 = 0x1_0000;

/// A context made by FDICreate: the program's callbacks and its ERF.
#[derive(Clone, Copy, Debug, Default)]
pub struct Context {
    open: u32,
    read: u32,
    write: u32,
    close: u32,
    seek: u32,
    erf: u32,
}

#[derive(Debug, Default)]
pub struct FdiState {
    contexts: HashMap<u32, Context>,
}

/// CABINET.DLL's ordinal exports.
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("cabinet.dll") {
        return None;
    }
    Some(match ordinal {
        20 => "FDICreate",
        21 => "FDIIsCabinet",
        22 => "FDICopy",
        23 => "FDIDestroy",
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "FDICreate" => 9,
        "FDIIsCabinet" => 3,
        "FDICopy" => 7,
        "FDIDestroy" => 1,
        _ => return None,
    })
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Open,
    Seek,
    Read,
    Close,
    Info,
    Copy(usize),
    /// Writing a file: how far after this chunk, the program's handle and
    /// the chunk's length.
    Write(usize, usize, u32, u32),
    CloseFile(usize),
}

/// One FDICopy.
#[derive(Debug)]
pub struct Job {
    context: Context,
    /// The cabinet's folder (as given, ending in a separator or empty).
    path: Vec<u8>,
    callback: u32,
    user: u32,
    phase: Phase,
    /// The cabinet being read, and its handle.
    handle: u32,
    data: Vec<u8>,
    /// Cabinets read: the first, then its continuations by name.
    volumes: Vec<(String, Vec<u8>)>,
    set: Option<CabSet>,
    folder: Option<(usize, Vec<u8>)>,
    /// Guest memory the job made: a data buffer, the notification, strings.
    buffer: u32,
    notification: u32,
    strings: Vec<u32>,
}

fn guest_string<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, text: &[u8]) -> u32 {
    let va = ctx.shared.borrow_mut().heap.alloc(text.len() as u32 + 1).unwrap_or(0);
    if va != 0 {
        let _ = memory.write_bytes(va, text);
        let _ = memory.write_bytes(va + text.len() as u32, &[0]);
    }
    va
}

fn free(ctx: &ApiContext, va: u32) {
    if va != 0 {
        ctx.shared.borrow_mut().heap.free(va);
    }
}

/// FDINOTIFICATION (40 bytes in a 32-bit process): cb, psz1, psz2, psz3,
/// pv, hf, date, time, attribs, setID, iCabinet, iFolder, fdie.
#[derive(Default)]
struct Notification {
    cb: u32,
    psz1: u32,
    psz2: u32,
    psz3: u32,
    pv: u32,
    hf: u32,
    date: u16,
    time: u16,
    attribs: u16,
    set_id: u16,
    cabinet: u16,
    folder: u16,
}

impl Notification {
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(40);
        for value in [self.cb, self.psz1, self.psz2, self.psz3, self.pv, self.hf] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in [self.date, self.time, self.attribs, self.set_id, self.cabinet, self.folder] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes
    }
}

impl Job {
    /// FDICopy(context, cabinet, path, flags, notify, decrypt, user).
    fn new<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, context: Context, args: &[u32]) -> Self {
        let cabinet = crate::win32::read_cstr(memory, args[1]);
        let path = crate::win32::read_cstr(memory, args[2]);
        let buffer = ctx.shared.borrow_mut().heap.alloc(CHUNK).unwrap_or(0);
        let notification = ctx.shared.borrow_mut().heap.alloc(64).unwrap_or(0);
        Job {
            context,
            path,
            callback: args[4],
            user: args[6],
            phase: Phase::Open,
            handle: 0,
            data: Vec::new(),
            volumes: vec![(String::from_utf8_lossy(&cabinet).into_owned(), Vec::new())],
            set: None,
            folder: None,
            buffer,
            notification,
            strings: Vec::new(),
        }
    }

    fn fail<M: GuestMemory + ?Sized>(&self, memory: &mut M, code: u32) -> Action {
        if self.context.erf != 0 {
            let _ = memory.write_u32(self.context.erf, code);
            let _ = memory.write_u32(self.context.erf + 4, 0);
            let _ = memory.write_u32(self.context.erf + 8, 1);
        }
        Action::Finish(0)
    }

    fn string<M: GuestMemory + ?Sized>(&mut self, ctx: &ApiContext, memory: &mut M, text: &[u8]) -> u32 {
        let va = guest_string(ctx, memory, text);
        self.strings.push(va);
        va
    }

    /// Open the next cabinet to read (the last in `volumes`).
    fn open<M: GuestMemory + ?Sized>(&mut self, ctx: &ApiContext, memory: &mut M) -> Action {
        let name = self.volumes.last().map(|(n, _)| n.clone()).unwrap_or_default();
        let full = [self.path.as_slice(), name.as_bytes()].concat();
        let text = self.string(ctx, memory, &full);
        self.phase = Phase::Open;
        self.data.clear();
        // _O_BINARY | _O_RDONLY, _S_IREAD | _S_IWRITE.
        Action::Call(self.context.open, vec![text, 0x8000, 0x180])
    }

    fn notify<M: GuestMemory + ?Sized>(&self, memory: &mut M, kind: u32, n: &Notification) -> Action {
        let _ = memory.write_bytes(self.notification, &n.bytes());
        Action::Call(self.callback, vec![kind, self.notification])
    }

    fn header(&self) -> (u16, u16) {
        let first = self.volumes.first().map(|(_, d)| d.as_slice()).unwrap_or(&[]);
        let u16_at = |at: usize| first.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        (u16_at(32), u16_at(34))
    }

    /// Offer file `index` to the program (or finish after the last).
    fn offer<M: GuestMemory + ?Sized>(&mut self, ctx: &ApiContext, memory: &mut M, index: usize) -> Action {
        let Some(file) = self.set.as_ref().and_then(|s| s.files.get(index)).cloned() else {
            return Action::Finish(1);
        };
        let name = self.string(ctx, memory, file.name.as_bytes());
        let (set_id, cabinet) = self.header();
        let n = Notification {
            cb: file.size,
            psz1: name,
            pv: self.user,
            date: file.date,
            time: file.time,
            attribs: file.attributes,
            set_id,
            cabinet,
            folder: file.folder as u16,
            ..Default::default()
        };
        self.phase = Phase::Copy(index);
        self.notify(memory, COPY_FILE, &n)
    }

    /// The next chunk of file `index` to write from `offset`, or its close.
    fn write<M: GuestMemory + ?Sized>(&mut self, ctx: &ApiContext, memory: &mut M, index: usize, offset: usize, target: u32) -> Action {
        let Some(set) = self.set.as_ref() else {
            return self.fail(memory, CORRUPT_CABINET);
        };
        let file = set.files[index].clone();
        if self.folder.as_ref().map(|(i, _)| *i) != Some(file.folder) {
            match set.folder_data(file.folder) {
                Ok(data) => self.folder = Some((file.folder, data)),
                Err(_) => return self.fail(memory, CORRUPT_CABINET),
            }
        }
        let data = &self.folder.as_ref().expect("filled").1;
        let (start, end) = (file.offset as usize, file.offset as usize + file.size as usize);
        if end > data.len() {
            return self.fail(memory, CORRUPT_CABINET);
        }
        if offset < file.size as usize {
            let chunk = &data[start + offset..end.min(start + offset + CHUNK as usize)];
            let _ = memory.write_bytes(self.buffer, chunk);
            self.phase = Phase::Write(index, offset + chunk.len(), target, chunk.len() as u32);
            return Action::Call(self.context.write, vec![target, self.buffer, chunk.len() as u32]);
        }
        let name = self.string(ctx, memory, file.name.as_bytes());
        let (set_id, cabinet) = self.header();
        let n = Notification {
            // Whether the file is to run after extraction (_A_EXEC).
            cb: u32::from(file.attributes & 0x40 != 0),
            psz1: name,
            pv: self.user,
            hf: target,
            date: file.date,
            time: file.time,
            attribs: file.attributes & !0x40,
            set_id,
            cabinet,
            folder: file.folder as u16,
            ..Default::default()
        };
        self.phase = Phase::CloseFile(index);
        self.notify(memory, CLOSE_FILE_INFO, &n)
    }

    /// The first step: open the cabinet.
    pub fn start<M: GuestMemory + ?Sized>(&mut self, ctx: &ApiContext, memory: &mut M) -> Action {
        self.open(ctx, memory)
    }

    /// The next step, given what the last call returned.
    pub fn step<M: GuestMemory + ?Sized>(&mut self, ctx: &ApiContext, memory: &mut M, result: u32) -> Action {
        match self.phase {
            Phase::Open => {
                if result == u32::MAX {
                    return self.fail(memory, CABINET_NOT_FOUND);
                }
                self.handle = result;
                self.phase = Phase::Seek;
                Action::Call(self.context.seek, vec![result, 0, 0])
            }
            Phase::Seek => {
                self.phase = Phase::Read;
                Action::Call(self.context.read, vec![self.handle, self.buffer, 36])
            }
            Phase::Read => {
                let wanted = if self.data.len() < 36 { 36 } else { CHUNK };
                if result == u32::MAX || result > wanted {
                    return self.fail(memory, NOT_A_CABINET);
                }
                self.data.extend(memory.read_bytes(self.buffer, result as usize).unwrap_or_default());
                if self.data.len() < 36 || &self.data[0..4] != b"MSCF" {
                    return self.fail(memory, NOT_A_CABINET);
                }
                let total = u32::from_le_bytes([self.data[8], self.data[9], self.data[10], self.data[11]]) as usize;
                if self.data.len() < total && result > 0 {
                    let want = ((total - self.data.len()) as u32).min(CHUNK);
                    return Action::Call(self.context.read, vec![self.handle, self.buffer, want]);
                }
                self.phase = Phase::Close;
                Action::Call(self.context.close, vec![self.handle])
            }
            Phase::Close => {
                let data = core::mem::take(&mut self.data);
                let next = cab::next_volume(&data);
                if let Some(last) = self.volumes.last_mut() {
                    last.1 = data;
                }
                if let Some(next) = next.filter(|n| self.volumes.len() < 64 && !self.volumes.iter().any(|(v, _)| v.eq_ignore_ascii_case(n))) {
                    self.volumes.push((next, Vec::new()));
                    return self.open(ctx, memory);
                }
                let volumes = &self.volumes;
                let set = CabSet::read(&volumes[0].1, |name| {
                    volumes
                        .iter()
                        .find(|(v, _)| v.eq_ignore_ascii_case(name))
                        .map(|(_, d)| d.clone())
                        .ok_or_else(|| CabError(format!("missing volume {name}")))
                });
                match set {
                    Ok(set) => self.set = Some(set),
                    Err(error) => {
                        if std::env::var_os("OTW_TRACE_CAB").is_some() {
                            eprintln!("[cab] {}: {error}", volumes[0].0);
                        }
                        return self.fail(memory, CORRUPT_CABINET);
                    }
                }
                let empty = self.string(ctx, memory, b"");
                let path = self.path.clone();
                let folder = self.string(ctx, memory, &path);
                let (set_id, cabinet) = self.header();
                let info = Notification { psz1: empty, psz2: empty, psz3: folder, pv: self.user, set_id, cabinet, ..Default::default() };
                self.phase = Phase::Info;
                self.notify(memory, CABINET_INFO, &info)
            }
            Phase::Info => {
                if result == u32::MAX {
                    return self.fail(memory, USER_ABORT);
                }
                self.offer(ctx, memory, 0)
            }
            Phase::Copy(index) => match result {
                u32::MAX => self.fail(memory, USER_ABORT),
                0 => self.offer(ctx, memory, index + 1),
                target => self.write(ctx, memory, index, 0, target),
            },
            Phase::Write(index, offset, target, length) => {
                if result != length {
                    return self.fail(memory, TARGET_FILE);
                }
                self.write(ctx, memory, index, offset, target)
            }
            Phase::CloseFile(index) => {
                if result == 0 {
                    return self.fail(memory, TARGET_FILE);
                }
                self.offer(ctx, memory, index + 1)
            }
        }
    }

    /// Give back the guest memory the job made.
    pub fn finish(self, ctx: &ApiContext) {
        for va in self.strings.into_iter().chain([self.buffer, self.notification]) {
            free(ctx, va);
        }
    }
}

/// FDIIsCabinet(context, handle, &FDICABINETINFO): the header's facts.
fn is_cabinet<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, context: &Context, handle: u32, info: u32) -> u32 {
    let buffer = ctx.shared.borrow_mut().heap.alloc(64).unwrap_or(0);
    let got = memory.call_guest(context.read, &[handle, buffer, 36]).unwrap_or(0);
    let header = memory.read_bytes(buffer, 36).unwrap_or_default();
    free(ctx, buffer);
    if got != 36 || header.get(0..4) != Some(b"MSCF") {
        if context.erf != 0 {
            let _ = memory.write_u32(context.erf, NOT_A_CABINET);
            let _ = memory.write_u32(context.erf + 8, 1);
        }
        return 0;
    }
    let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
    let flags = u16_at(30);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&header[8..12]);
    for value in [u16_at(26), u16_at(28), u16_at(32), u16_at(34)] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for bit in [4, 1, 2] {
        bytes.extend_from_slice(&u32::from(flags & bit != 0).to_le_bytes());
    }
    let _ = memory.write_bytes(info, &bytes);
    1
}

impl jobs::Steps for Job {
    fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u32) -> Action {
        Job::step(self, ctx, memory, result)
    }

    fn finish(self: Box<Self>, ctx: &ApiContext) {
        Job::finish(*self, ctx);
    }
}

/// FDICopy(context, cabinet, path, flags, notify, decrypt, user) as a job.
pub fn start<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, args: &[u32]) -> (Option<jobs::Job>, Action) {
    let Some(context) = ctx.shared.borrow().ext.get::<FdiState>().contexts.get(&args[0]).copied() else {
        return (None, Action::Finish(0));
    };
    let mut job = Job::new(ctx, memory, context, args);
    let action = job.start(ctx, memory);
    (Some(Box::new(job)), action)
}

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    arg_count(name)?;
    let value = match name {
        // (alloc, free, open, read, write, close, seek, cpu, &erf)
        "FDICreate" => {
            let handle = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
            let context = Context { open: args[2], read: args[3], write: args[4], close: args[5], seek: args[6], erf: args[8] };
            ctx.shared.borrow_mut().ext.get_mut::<FdiState>().contexts.insert(handle, context);
            handle
        }
        "FDIDestroy" => {
            let known = ctx.shared.borrow_mut().ext.get_mut::<FdiState>().contexts.remove(&args[0]).is_some();
            if known {
                free(ctx, args[0]);
            }
            u32::from(known)
        }
        "FDIIsCabinet" => {
            let Some(context) = ctx.shared.borrow().ext.get::<FdiState>().contexts.get(&args[0]).copied() else {
                return Some(ApiOutcome::cdecl(0));
            };
            is_cabinet(ctx, memory, &context, args[1], args[2])
        }
        // Called as an import: each callback made from inside the call.
        "FDICopy" => jobs::call_directly(ctx, memory, "FDICopy", args),
        _ => return None,
    };
    Some(ApiOutcome::cdecl(value))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    /// A stored cabinet with two files ("a.txt", "dir\\b.bin") in one
    /// folder.
    fn cabinet() -> Vec<u8> {
        let files: [(&str, &[u8]); 2] = [("a.txt", b"hello"), ("dir\\b.bin", b"world!")];
        let data: Vec<u8> = files.iter().flat_map(|(_, d)| d.iter().copied()).collect();
        let mut entries = Vec::new();
        let mut offset = 0u32;
        for (name, body) in files {
            entries.extend_from_slice(&(body.len() as u32).to_le_bytes());
            entries.extend_from_slice(&offset.to_le_bytes());
            entries.extend_from_slice(&0u16.to_le_bytes()); // folder
            entries.extend_from_slice(&0x5021u16.to_le_bytes()); // date
            entries.extend_from_slice(&0x6000u16.to_le_bytes()); // time
            entries.extend_from_slice(&0x20u16.to_le_bytes()); // attributes
            entries.extend_from_slice(name.as_bytes());
            entries.push(0);
            offset += body.len() as u32;
        }
        let files_at = 36 + 8;
        let data_at = files_at + entries.len();
        let total = data_at + 8 + data.len();
        let mut cab = Vec::new();
        cab.extend_from_slice(b"MSCF");
        cab.extend_from_slice(&0u32.to_le_bytes());
        cab.extend_from_slice(&(total as u32).to_le_bytes());
        cab.extend_from_slice(&0u32.to_le_bytes());
        cab.extend_from_slice(&(files_at as u32).to_le_bytes());
        cab.extend_from_slice(&0u32.to_le_bytes());
        cab.extend_from_slice(&[3, 1]);
        cab.extend_from_slice(&1u16.to_le_bytes()); // folders
        cab.extend_from_slice(&2u16.to_le_bytes()); // files
        cab.extend_from_slice(&0u16.to_le_bytes()); // flags
        cab.extend_from_slice(&0x1234u16.to_le_bytes()); // set
        cab.extend_from_slice(&0u16.to_le_bytes()); // index
        cab.extend_from_slice(&(data_at as u32).to_le_bytes());
        cab.extend_from_slice(&1u16.to_le_bytes()); // one block
        cab.extend_from_slice(&0u16.to_le_bytes()); // stored
        cab.extend_from_slice(&entries);
        cab.extend_from_slice(&0u32.to_le_bytes()); // checksum
        cab.extend_from_slice(&(data.len() as u16).to_le_bytes());
        cab.extend_from_slice(&(data.len() as u16).to_le_bytes());
        cab.extend_from_slice(&data);
        cab
    }

    const OPEN: u32 = 0x100;
    const READ: u32 = 0x101;
    const WRITE: u32 = 0x102;
    const CLOSE: u32 = 0x103;
    const SEEK: u32 = 0x104;
    const NOTIFY: u32 = 0x105;

    /// Play the program's side: a cabinet behind handle 7, files written
    /// to handles from 20 on, `skip` names left out.
    fn run(skip: &[&str]) -> (Action, Vec<(String, Vec<u8>)>, Vec<u32>) {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let cab = cabinet();
        let context = Context { open: OPEN, read: READ, write: WRITE, close: CLOSE, seek: SEEK, erf: 0x3000 };
        let _ = memory.write_bytes(0x2000, b"container\0");
        let _ = memory.write_bytes(0x2100, b"\0");
        let mut job = Job::new(&ctx, &mut memory, context, &[1, 0x2000, 0x2100, 0, NOTIFY, 0, 0x99]);
        let mut action = job.start(&ctx, &mut memory);
        let (mut position, mut files, mut kinds) = (0usize, Vec::<(String, Vec<u8>)>::new(), Vec::new());
        let mut next_handle = 20;
        for _ in 0..1000 {
            let Action::Call(function, ref args) = action else { break };
            let result = match function {
                OPEN => {
                    assert_eq!(crate::win32::read_cstr(&mut memory, args[0]), b"container");
                    7
                }
                SEEK => {
                    position = args[1] as usize;
                    0
                }
                READ => {
                    let end = (position + args[2] as usize).min(cab.len());
                    let _ = memory.write_bytes(args[1], &cab[position..end]);
                    let got = end - position;
                    position = end;
                    got as u32
                }
                CLOSE => 0,
                WRITE => {
                    let bytes = memory.read_bytes(args[1], args[2] as usize).unwrap();
                    files.last_mut().unwrap().1.extend(bytes);
                    args[2]
                }
                NOTIFY => {
                    kinds.push(args[0]);
                    let block = memory.read_bytes(args[1], 40).unwrap();
                    let field = |at: usize| u32::from_le_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
                    assert_eq!(field(16), 0x99, "the user's pointer comes back");
                    match args[0] {
                        COPY_FILE => {
                            let name = String::from_utf8(crate::win32::read_cstr(&mut memory, field(4))).unwrap();
                            if skip.contains(&name.as_str()) {
                                0
                            } else {
                                files.push((name, Vec::new()));
                                next_handle += 1;
                                next_handle
                            }
                        }
                        CLOSE_FILE_INFO => {
                            assert_eq!(field(20), next_handle, "the file's handle comes back");
                            1
                        }
                        _ => 0,
                    }
                }
                other => panic!("unexpected call {other:#x}"),
            };
            action = job.step(&ctx, &mut memory, result);
        }
        job.finish(&ctx);
        (action, files, kinds)
    }

    #[test]
    fn copies_files_through_the_programs_callbacks() {
        let (action, files, kinds) = run(&[]);
        assert_eq!(action, Action::Finish(1));
        assert_eq!(files, [("a.txt".to_string(), b"hello".to_vec()), ("dir\\b.bin".to_string(), b"world!".to_vec())]);
        assert_eq!(kinds, [CABINET_INFO, COPY_FILE, CLOSE_FILE_INFO, COPY_FILE, CLOSE_FILE_INFO]);
    }

    #[test]
    fn skips_files_the_program_declines() {
        let (action, files, kinds) = run(&["a.txt"]);
        assert_eq!(action, Action::Finish(1));
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "dir\\b.bin");
        assert_eq!(kinds, [CABINET_INFO, COPY_FILE, COPY_FILE, CLOSE_FILE_INFO]);
    }
}
