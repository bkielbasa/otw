//! A program of several threads and apartments for the tests of
//! `apartment`, `proxy`, `git` and `psreg` (#1622): the objects and streams
//! `scripts/windows-oracle/com1622.c` makes, in Rust, each method a fake
//! address that the memory's `call_guest_at` answers, its threads run one
//! at a time by the test. A thread that waits comes off the CPU at once
//! (its call is made again), as a program's thread does in OTW.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

pub const WINDOWS: &str = include_str!("testdata/com1622-windows.txt");

/// The fake methods: FUNCTIONS + kind * 0x100 + slot * 8.
const FUNCTIONS: u64 = 0x7000_0000;
const VTABLES: u32 = 0x6000_0000;
pub const STREAM: u64 = 1;
pub const PERSIST: u64 = 2;
pub const DISPATCH: u64 = 3;
pub const CUSTOM: u64 = 4;
pub const AUTO: u64 = 5;
/// IClassFactory (#1793): CreateInstance is a test's hook's.
pub const FACTORY: u64 = 6;
/// Where an object's interfaces are: its IPersist (its IUnknown) first.
const FACES: [(u64, u64); 5] = [(PERSIST, 0), (DISPATCH, 0x10), (CUSTOM, 0x20), (AUTO, 0x30), (FACTORY, 0x38)];
/// The channel window's procedure, when the test gives the process one.
pub const CHANNEL_ADDRESS: u32 = 0x7F00_0000;

/// {xxxxxxxx-0000-0000-C000-000000000046}
pub const fn ole(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}
pub const ICUSTOM: [u8; 16] = [0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xBB, 0x01];
pub const IAUTO: [u8; 16] = [0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xBB, 0x02];
/// IAuto1622 under another IID, which a test registers (the registry is
/// the process's: the other tests' IAuto1622 stays unregistered).
pub const IAUTO_REGISTERED: [u8; 16] = [0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xBB, 0x0A];

/// IAuto1622 under another IID, marshalled by a MIDL proxy DLL's format
/// strings in a test (#1672).
pub const IMIDL: [u8; 16] = [0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xBB, 0x0B];

/// The probe's IArgs1622 (its `arg` round), had as IAuto1622's face.
pub const IARGS: [u8; 16] = [0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0x16, 0x16, 0x22, 0x16, 0x22, 0x16, 0x22, 0xBB, 0x04];

/// The IIDs the probe asks for, by its names, written in the program's
/// memory at `iid(index)`.
pub const IIDS: &[(&str, [u8; 16])] = &[
    ("unknown", ole(0)),
    ("persist", ole(0x10C)),
    ("dispatch", ole(0x2_0400)),
    ("custom", ICUSTOM),
    ("stream", ole(0xC)),
    ("marshal", ole(3)),
    ("clientsecurity", ole(0x13D)),
    ("multiqi", ole(0x20)),
    ("rpcoptions", ole(0x144)),
    ("callfactory", [0x30, 0x3a, 0x73, 0x1c, 0x1c, 0x2a, 0xce, 0x11, 0xad, 0xe5, 0x00, 0xaa, 0x00, 0x44, 0x77, 0x3d]),
    ("proxymanager", ole(8)),
    ("agile", [0x94, 0x2b, 0xea, 0x94, 0xcc, 0xe9, 0xe0, 0x49, 0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]),
    ("stdmarshalinfo", ole(0x18)),
    ("extconn", ole(0x19)),
    ("nomarshal", [0x1b, 0x69, 0xc8, 0xec, 0xdb, 0xc1, 0xc0, 0x4d, 0x85, 0x5e, 0x65, 0xf6, 0xc5, 0x51, 0xaf, 0x49]),
    ("auto", IAUTO),
    ("autoreg", IAUTO_REGISTERED),
];
const IID_AT: u64 = 0x100;
/// Where the tests' out values are.
pub const OUT: u64 = 0x800;
pub const OUT2: u64 = 0x810;

pub fn iid(name: &str) -> u64 {
    IID_AT + 16 * IIDS.iter().position(|(n, _)| *n == name).unwrap_or_else(|| panic!("{name}")) as u64
}

#[derive(Default)]
pub struct Stream {
    pub data: Vec<u8>,
    pub pos: usize,
    pub refs: i32,
}

#[derive(Default, Clone, Copy)]
pub struct Object {
    pub refs: i32,
    /// The thread its last method ran on.
    pub ran_on: u32,
}

pub struct World {
    pub memory: Sparse,
    pub ctx: ApiContext,
    pub streams: BTreeMap<u64, Stream>,
    pub objects: BTreeMap<u64, Object>,
    pub thread: u32,
    next: u64,
    /// The XMM registers' low halves as the program's call has them.
    pub xmm: [u64; 4],
    /// The floating-point arguments a method was given.
    pub floats: Vec<(Vec<u64>, Vec<bool>)>,
    /// A test's methods (kind, slot, arguments; None: the world's own).
    pub hook: Option<fn(&mut World, u64, u64, &[u64]) -> Option<u64>>,
    /// What a test's methods saw.
    pub seen: BTreeMap<&'static str, u64>,
    /// The threads CreateThread made (#1669: the MTA's).
    pub created: Vec<u32>,
    /// A test's function at [`CALLBACK_ADDRESS`] (a context callback's,
    /// #1674): what it returns.
    pub callback: Option<fn(&mut World, &[u64]) -> u64>,
}

/// Where a test's plain function is (`World::callback`).
pub const CALLBACK_ADDRESS: u32 = 0x7F00_0020;
/// Where `World::see` writes what it asks.
pub const SEEN: u64 = 0x880;

/// The start routine of the MTA's threads, when the test gives the process
/// one (#1669), and the first thread ID CreateThread gives.
pub const WORKER_ADDRESS: u32 = 0x7F00_0010;
pub const FIRST_CREATED: u32 = 0x900;

impl World {
    pub fn new(ptr_size: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut world = Self { memory: Sparse::new(ptr_size), ctx, streams: BTreeMap::new(), objects: BTreeMap::new(), thread: 1, next: 0x5000_0000, xmm: [0; 4], floats: Vec::new(), hook: None, seen: BTreeMap::new(), created: Vec::new(), callback: None };
        for kind in 1..=6 {
            for slot in 0..16 {
                let at = VTABLES + kind as u32 * 0x100 + slot * ptr_size;
                world.memory.write_ptr(at, FUNCTIONS + kind * 0x100 + u64::from(slot) * 8).unwrap();
            }
        }
        for (index, (_, guid)) in IIDS.iter().enumerate() {
            world.memory.write_bytes(IID_AT as u32 + 16 * index as u32, guid).unwrap();
        }
        world
    }

    /// Thread `thread` in a single-threaded (`sta`) or the multithreaded
    /// apartment.
    pub fn apartment(&mut self, thread: u32, sta: bool) {
        self.ctx.shared.borrow_mut().nt.apartments.insert(thread, u32::from(!sta));
    }

    /// The process has its image's entry point for the channel window.
    pub fn with_channel_window(&mut self) {
        let mut builtin: std::collections::HashMap<String, u32> = (*self.ctx.builtin).clone();
        builtin.insert(crate::win32::nt6::apartment::CHANNEL_PROC.to_string(), CHANNEL_ADDRESS);
        self.ctx.builtin = std::rc::Rc::new(builtin);
    }

    /// The process has its image's start routine for the MTA's threads
    /// (#1669): a call from an STA into the MTA is a new thread's to carry
    /// out.
    pub fn with_mta_workers(&mut self) {
        let mut builtin: std::collections::HashMap<String, u32> = (*self.ctx.builtin).clone();
        builtin.insert(crate::win32::nt6::apartment::MTA_WORKER.to_string(), WORKER_ADDRESS);
        self.ctx.builtin = std::rc::Rc::new(builtin);
    }

    /// Each of the MTA's threads runs (until it waits): the calls into the
    /// MTA are carried out.
    pub fn pump_mta(&mut self) {
        for worker in crate::win32::nt6::apartment::workers(&self.ctx) {
            let running = std::mem::replace(&mut self.thread, worker);
            self.api(crate::win32::nt6::apartment::MTA_WORKER, &[0]);
            self.thread = running;
        }
    }

    fn place(&mut self, kind: u64) -> u64 {
        let at = self.next;
        self.next += 0x100;
        self.memory.write_ptr(at as u32, u64::from(VTABLES) + kind * 0x100).unwrap();
        at
    }

    pub fn stream(&mut self) -> u64 {
        let at = self.place(STREAM);
        self.streams.insert(at, Stream { data: Vec::new(), pos: 0, refs: 1 });
        at
    }

    pub fn rewind(&mut self, stream: u64) {
        self.streams.get_mut(&stream).unwrap().pos = 0;
    }

    /// An object of the probe's: IPersist (its IUnknown), IDispatch,
    /// ICustom1622 and IAuto1622.
    pub fn object(&mut self) -> u64 {
        let at = self.place(PERSIST);
        for (kind, offset) in FACES {
            self.memory.write_ptr((at + offset) as u32, u64::from(VTABLES) + kind * 0x100).unwrap();
        }
        self.objects.insert(at, Object { refs: 1, ..Default::default() });
        at
    }

    pub fn face(&self, object: u64, kind: u64) -> u64 {
        object + FACES.iter().find(|(k, _)| *k == kind).unwrap().1
    }

    pub fn refs(&self, object: u64) -> i32 {
        self.objects[&object].refs
    }

    pub fn ran_on(&self, object: u64) -> u32 {
        self.objects[&object].ran_on
    }

    pub fn put(&mut self, at: u64, value: u64) {
        self.memory.write_ptr(at as u32, value).unwrap();
    }

    pub fn get(&mut self, at: u64) -> u64 {
        self.memory.read_ptr(at as u32).unwrap()
    }

    /// The object one of its interfaces belongs to.
    fn base(&self, this: u64) -> Option<(u64, u64)> {
        self.objects.keys().find(|&&at| this >= at && this < at + 0x40).map(|&at| (at, this - at))
    }

    /// QueryInterface of the object `this` is an interface of.
    pub fn query(&mut self, this: u64, riid: u64, out: u64) -> u64 {
        let (object, _) = self.base(this).unwrap();
        let iid: [u8; 16] = self.memory.read_bytes(riid as u32, 16).unwrap().try_into().unwrap();
        let kind = match iid {
            i if i == ole(0) || i == ole(0x10C) => Some(PERSIST),
            i if i == ole(0x2_0400) => Some(DISPATCH),
            ICUSTOM => Some(CUSTOM),
            IAUTO | IAUTO_REGISTERED | IARGS | IMIDL => Some(AUTO),
            i if i == ole(1) => Some(FACTORY),
            _ => None,
        };
        let Some(kind) = kind else {
            self.put(out, 0);
            return 0x8000_4002;
        };
        let face = self.face(object, kind);
        self.put(out, face);
        self.objects.get_mut(&object).unwrap().refs += 1;
        0
    }

    /// A call of `name` (OLE32's, through `nt6`) on the running thread:
    /// its result.
    pub fn api(&mut self, name: &str, args: &[u64]) -> u64 {
        self.outcome(name, args).wide.unwrap()
    }

    pub fn outcome(&mut self, name: &str, args: &[u64]) -> crate::win32::ApiOutcome {
        let ctx = self.ctx.clone();
        crate::win32::nt6::call(&ctx, self, name, args).unwrap_or_else(|| panic!("{name}"))
    }

    /// Thread `owner` carries out the calls made into its apartment (its
    /// channel window's WM_USER dispatched).
    pub fn pump(&mut self, owner: u32) {
        let running = std::mem::replace(&mut self.thread, owner);
        self.api(crate::win32::nt6::apartment::CHANNEL_PROC, &[0, crate::win32::nt6::apartment::WM_USER as u64, 0, 0]);
        self.thread = running;
    }

    /// A call that may wait for apartment `owner`: made, `owner` carries it
    /// out if it waits for it, and it is made again (as when the thread
    /// comes back on the CPU).
    pub fn through(&mut self, owner: u32, name: &str, args: &[u64]) -> crate::win32::ApiOutcome {
        let first = self.outcome(name, args);
        if crate::win32::nt6::apartment::incoming(&self.ctx, crate::win32::nt6::apartment::MTA) {
            // (A call into the MTA: its threads'.)
            self.pump_mta();
            return self.outcome(name, args);
        }
        if !crate::win32::nt6::apartment::incoming(&self.ctx, owner) {
            return first;
        }
        self.pump(owner);
        self.outcome(name, args)
    }

    /// What the probe's `see()` records, asked on the running thread, in
    /// `seen`: the thread, CoGetApartmentType's type (u64::MAX: none) and
    /// qualifier, CoGetCallerTID's HRESULT and thread, CoGetCurrentProcess
    /// and CoGetContextToken (0: none) (#1669, #1674).
    pub fn see(&mut self) {
        let thread = self.thread;
        let (kind, qualifier) = crate::win32::nt6::apartment::apartment_type(&self.ctx, thread).map_or((u64::MAX, 0), |(k, q)| (u64::from(k), u64::from(q)));
        self.put(SEEN, 0xAAAA);
        let caller_hr = self.api("CoGetCallerTID", &[SEEN]);
        let caller = u64::from(self.memory.read_u32(SEEN as u32).unwrap());
        let number = self.api("CoGetCurrentProcess", &[]);
        self.put(SEEN, 0);
        let token = if self.api("CoGetContextToken", &[SEEN]) == 0 { self.get(SEEN) } else { 0 };
        for (key, value) in [("tid", u64::from(thread)), ("apt", kind), ("q", qualifier), ("chr", caller_hr), ("ctid", caller), ("proc", number), ("token", token)] {
            self.seen.insert(key, value);
        }
    }

    /// The probe's line `prefix` in Windows' output.
    pub fn windows(prefix: &str) -> &'static str {
        WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"))
    }
}

impl GuestMemory for World {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
    fn create_thread(&mut self, _entry: u32, _param: u32, _stack_size: u32) -> Option<u32> {
        let thread = FIRST_CREATED + self.created.len() as u32;
        self.created.push(thread);
        Some(thread)
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm[index]
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(u64::from(func), &wide).map(|value| value as u32)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        self.call_guest(func, args)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(u64::from(func), args)
    }
    fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        self.floats.push((args.to_vec(), floats.to_vec()));
        self.call_guest_at(func, args).map(|value| (value, 0))
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        if func == u64::from(CALLBACK_ADDRESS) {
            let callback = self.callback?;
            return Some(callback(self, args));
        }
        if func == u64::from(CHANNEL_ADDRESS) {
            let ctx = self.ctx.clone();
            return crate::win32::nt6::apartment::call(&ctx, self, crate::win32::nt6::apartment::CHANNEL_PROC, args);
        }
        let (kind, slot) = ((func - FUNCTIONS) >> 8, (func & 0xFF) / 8);
        let this = args[0];
        let arg = |i: usize| args.get(i).copied().unwrap_or(0);
        let thread = self.thread;
        Some(match (kind, slot) {
            (STREAM, 1) | (STREAM, 2) => {
                let stream = self.streams.get_mut(&this)?;
                stream.refs += if slot == 1 { 1 } else { -1 };
                stream.refs as u64
            }
            (STREAM, 3) => {
                let stream = self.streams.get_mut(&this)?;
                let n = (arg(2) as usize).min(stream.data.len().saturating_sub(stream.pos));
                let bytes = stream.data[stream.pos..stream.pos + n].to_vec();
                stream.pos += n;
                self.memory.write_bytes(arg(1) as u32, &bytes)?;
                if arg(3) != 0 {
                    self.memory.write_u32(arg(3) as u32, n as u32)?;
                }
                0
            }
            (STREAM, 4) => {
                let bytes = self.memory.read_bytes(arg(1) as u32, arg(2) as usize)?;
                let stream = self.streams.get_mut(&this)?;
                let end = stream.pos + bytes.len();
                if stream.data.len() < end {
                    stream.data.resize(end, 0);
                }
                stream.data[stream.pos..end].copy_from_slice(&bytes);
                stream.pos = end;
                0
            }
            (STREAM, 5) => {
                let (offset, origin) = if self.ptr_size() == 4 { ((arg(1) | arg(2) << 32) as i64, arg(3)) } else { (arg(1) as i64, arg(2)) };
                let stream = self.streams.get_mut(&this)?;
                let base = match origin {
                    0 => 0,
                    1 => stream.pos as i64,
                    _ => stream.data.len() as i64,
                };
                stream.pos = (base + offset) as usize;
                0
            }
            // (An interface the test's object has besides.)
            (_, 0) => match self.hook.and_then(|hook| hook(self, kind, slot, args)) {
                Some(answer) => answer,
                None => self.query(this, arg(1), arg(2)),
            },
            (_, 1) | (_, 2) => {
                let (object, _) = self.base(this)?;
                let object = self.objects.get_mut(&object)?;
                object.refs += if slot == 1 { 1 } else { -1 };
                object.refs as u64
            }
            _ => {
                let (object, _) = self.base(this)?;
                self.objects.get_mut(&object)?.ran_on = thread;
                if let Some(hook) = self.hook {
                    if let Some(value) = hook(self, kind, slot, args) {
                        return Some(value);
                    }
                }
                match (kind, slot) {
                    // IDispatch::GetTypeInfoCount(&n): none.
                    (DISPATCH, 3) => {
                        self.memory.write_u32(arg(1) as u32, 0)?;
                        0
                    }
                    // GetIDsOfNames(riid, names, n, lcid, ids): 7.
                    (DISPATCH, 5) => {
                        self.memory.write_u32(arg(5) as u32, 7)?;
                        0
                    }
                    // IAuto1622::Ping(a, b, &r): a * 10 + b.
                    (AUTO, 3) => {
                        self.memory.write_u32(arg(3) as u32, (arg(1) * 10 + arg(2)) as u32)?;
                        0
                    }
                    // Mix(d, &r): d * 4.
                    (AUTO, 4) => {
                        self.memory.write_u32(arg(2) as u32, (f64::from_bits(arg(1)) * 4.0) as u32)?;
                        0
                    }
                    _ => 0,
                }
            }
        })
    }
}
