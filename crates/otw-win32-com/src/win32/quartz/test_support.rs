//! What the DirectShow tests share: a process with the probe's filters in
//! it (`scripts/windows-oracle/graph2756.cpp`: a source and a renderer of
//! one pin each, which log what is called on them as the probe prints it)
//! and the few Windows functions the objects here call.
//!
//! In a 64-bit process the filters lie above 4 GiB, as a program's own
//! objects do.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use super::iface::{self, Iface};
use super::{E_NOINTERFACE, E_NOTIMPL, S_FALSE, S_OK};
use crate::win32::nt6::testing::Sparse;
use crate::win32::oleaut::abi::{kinds, Kind};
use crate::win32::winrt::guid_bytes;
use crate::win32::{ApiContext, GuestMemory};

const BUILTIN: u32 = 0x7100_0000;
/// Where the thunks of Windows' functions start.
const DYNAMIC: u32 = 0x7200_0000;
/// The filters, `EACH` bytes apart, each with its interfaces `FACE` apart.
const FILTERS: u64 = 0x3000_0000;
const EACH: u64 = 0x1000;
const FACE: u64 = 0x20;
const HIGH: u64 = 0x2_0000_0000;
/// The interfaces' vtables and the addresses of their methods.
const VTABLES: u64 = 0x3100_0000;
const CODE: u64 = 0x3200_0000;
const TABLE: u64 = 0x400;
/// The one window there is.
pub const WINDOW: u64 = 0x1234;
/// Where the tests keep what they pass by address.
pub const AT: u64 = 0x1000_0000;

/// A filter's interfaces, in this order in its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kinds {
    Filter,
    Misc,
    Seek,
    Clock,
    Pin,
    EnumPins,
    Audio,
}

const KINDS: [Kinds; 7] = [Kinds::Filter, Kinds::Misc, Kinds::Seek, Kinds::Clock, Kinds::Pin, Kinds::EnumPins, Kinds::Audio];

/// The probe's filter.
#[derive(Clone, Debug)]
pub struct Filter {
    pub label: &'static str,
    pub renderer: bool,
    pub has_seek: bool,
    pub has_clock: bool,
    pub has_misc: bool,
    pub has_audio: bool,
    pub refs: i64,
    pub state: u32,
    pub pause_answer: u32,
    pub state_answer: u32,
    /// The renderer's pin refuses with this.
    pub receive: u32,
    pub peer: u64,
    pub sync: u64,
    pub now: i64,
    pub duration: i64,
    pub stop: i64,
    /// The time it was last run with.
    pub ran: i64,
    pub volume: u32,
    /// Its pin enumerator was at the end.
    pub listed: bool,
}

pub fn filter(label: &'static str, renderer: bool) -> Filter {
    Filter {
        label,
        renderer,
        has_seek: false,
        has_clock: false,
        has_misc: true,
        has_audio: false,
        refs: 1,
        state: 0,
        pause_answer: S_OK,
        state_answer: S_OK,
        receive: S_OK,
        peer: 0,
        sync: 0,
        now: 0,
        duration: 50_000_000,
        stop: 50_000_000,
        ran: 0,
        volume: 0,
        listed: false,
    }
}

type Waiter<'a> = Box<dyn FnMut(&mut World) + 'a>;

pub struct World<'a> {
    pub ctx: &'a ApiContext,
    memory: Sparse,
    high: Sparse,
    names: HashMap<u32, String>,
    xmm: [u64; 4],
    pub filters: Vec<Filter>,
    /// What was called on the filters, as the probe prints it.
    pub log: Vec<String>,
    /// The time of the filters' own clocks.
    pub now: i64,
    /// Messages posted to the window: wParam and lParam.
    pub posted: VecDeque<(u64, u64)>,
    /// The events there are: whether each is set, and stays set.
    pub events: HashMap<u64, (bool, bool)>,
    pub released: Vec<u64>,
    /// The threads made: their start and parameter.
    pub threads: Vec<(u32, u32)>,
    /// What happens while a thread waits for what is not signalled.
    pub waiting: Option<Waiter<'a>>,
    pub waits: u32,
}

/// A process's context with OTW's methods and functions at addresses.
pub fn context(ptr: u32) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr == 8;
    let names = super::entry_names().into_iter().enumerate();
    let mut builtin: HashMap<String, u32> = names.map(|(i, name)| (name, BUILTIN + 16 * i as u32)).collect();
    builtin.insert("__dynamic_base".to_owned(), DYNAMIC);
    ctx.builtin = Rc::new(builtin);
    ctx
}

impl<'a> World<'a> {
    pub fn new(ctx: &'a ApiContext, ptr: u32) -> World<'a> {
        let names = ctx.builtin.iter().map(|(name, &at)| (at, name.clone())).collect();
        World {
            ctx,
            memory: Sparse::new(ptr),
            high: Sparse::new(ptr),
            names,
            xmm: [0; 4],
            filters: Vec::new(),
            log: Vec::new(),
            now: 1_000_000_000,
            posted: VecDeque::new(),
            events: HashMap::new(),
            released: Vec::new(),
            threads: Vec::new(),
            waiting: None,
            waits: 0,
        }
    }

    fn ptr(&self) -> u64 {
        u64::from(self.ptr_size())
    }

    /// The filter put in memory: its IBaseFilter.
    pub fn add(&mut self, filter: Filter) -> u64 {
        let index = self.filters.len();
        self.filters.push(filter);
        for (kind, _) in KINDS.iter().enumerate() {
            let table = VTABLES + kind as u64 * TABLE;
            for slot in 0..64 {
                self.put_ptr(table + slot * self.ptr(), CODE + kind as u64 * TABLE + slot);
            }
        }
        for (at, &kind) in KINDS.iter().enumerate() {
            self.put_ptr(self.face(index, kind), VTABLES + at as u64 * TABLE);
        }
        self.face(index, Kinds::Filter)
    }

    pub fn face(&self, index: usize, kind: Kinds) -> u64 {
        let high = if self.ptr() == 8 { HIGH } else { 0 };
        high + FILTERS + index as u64 * EACH + KINDS.iter().position(|&k| k == kind).unwrap() as u64 * FACE
    }

    pub fn put_ptr(&mut self, at: u64, value: u64) {
        let size = self.ptr() as usize;
        self.write_bytes_at(at, &value.to_le_bytes()[..size]).unwrap();
    }

    pub fn put_u32(&mut self, at: u64, value: u32) {
        self.write_bytes_at(at, &value.to_le_bytes()).unwrap();
    }

    pub fn put_u64(&mut self, at: u64, value: u64) {
        self.write_bytes_at(at, &value.to_le_bytes()).unwrap();
    }

    pub fn u32(&mut self, at: u64) -> u32 {
        u32::from_le_bytes(self.read_bytes_at(at, 4).unwrap().try_into().unwrap())
    }

    pub fn u64(&mut self, at: u64) -> u64 {
        u64::from_le_bytes(self.read_bytes_at(at, 8).unwrap().try_into().unwrap())
    }

    pub fn ptr_at(&mut self, at: u64) -> u64 {
        if self.ptr() == 8 { self.u64(at) } else { u64::from(self.u32(at)) }
    }

    /// `text` in memory at `at`, which it returns.
    pub fn text(&mut self, at: u64, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.write_bytes_at(at, &bytes).unwrap();
        at
    }

    pub fn guid(&mut self, at: u64, guid: &str) -> u64 {
        self.write_bytes_at(at, &guid_bytes(guid)).unwrap();
        at
    }

    /// The object of class `clsid`, asked for as `iid` (None: the HRESULT).
    pub fn create(&mut self, clsid: &str, outer: u64, iid: &str) -> Result<u64, u32> {
        let ctx = self.ctx;
        self.put_ptr(AT, 77);
        let hr = super::create(ctx, self, &guid_bytes(clsid), outer, &guid_bytes(iid), AT).unwrap();
        let made = self.ptr_at(AT);
        if hr == S_OK { Ok(made) } else { assert_eq!(made, 0); Err(hr) }
    }

    /// Method `name` of OTW's interface pointer `object`, called as a
    /// program of this pointer size calls it (a double by its bits).
    pub fn call(&mut self, object: u64, iface: Iface, name: &str, args: &[u64]) -> u32 {
        let entry = iface::entry_name(iface, name);
        let (_, _, spec) = iface::parse(&entry).unwrap_or_else(|| panic!("{entry}"));
        assert_eq!(spec.len(), args.len(), "{entry}");
        // (Through the vtable: the pointer is one of that interface.)
        let slot = iface.methods().position(|(method, _)| method == name).unwrap() as u64;
        let (table, size) = (self.ptr_at(object), self.ptr());
        assert_eq!(self.ptr_at(table + slot * size), u64::from(self.ctx.builtin_proc(&entry)), "{entry}");
        let mut all = vec![object];
        for (index, (&arg, kind)) in args.iter().zip(kinds(spec)).enumerate() {
            match kind {
                Kind::Wide | Kind::Double if size == 4 => all.extend([arg & 0xFFFF_FFFF, arg >> 32]),
                Kind::Double => {
                    self.xmm[index + 1] = arg;
                    all.push(0);
                }
                _ => all.push(arg),
            }
        }
        let ctx = self.ctx;
        let outcome = super::call(ctx, self, &entry, &all).unwrap();
        assert_eq!(outcome.arg_count, all.len(), "{entry}");
        outcome.value
    }

    /// The object's interface `iid`.
    pub fn query(&mut self, object: u64, of: Iface, iid: &str) -> Result<u64, u32> {
        self.guid(AT + 0x10, iid);
        match self.call(object, of, "QueryInterface", &[AT + 0x10, AT + 0x20]) {
            S_OK => Ok(self.ptr_at(AT + 0x20)),
            hr => {
                assert_eq!(self.ptr_at(AT + 0x20), 0);
                Err(hr)
            }
        }
    }

    /// The threads made since the last time, run to their ends.
    pub fn run_threads(&mut self) {
        let ctx = self.ctx;
        for (entry, param) in std::mem::take(&mut self.threads) {
            let name = self.names[&entry].clone();
            super::call(ctx, self, &name, &[u64::from(param)]).unwrap();
        }
    }

    fn function(&mut self, name: &str, args: &[u64]) -> u64 {
        match name {
            "CreateEventW" => {
                let handle = 0x100 + 4 * self.events.len() as u64;
                self.events.insert(handle, (args[2] != 0, args[1] != 0));
                handle
            }
            "SetEvent" | "ResetEvent" => {
                self.events.entry(args[0]).or_default().0 = name == "SetEvent";
                1
            }
            "CloseHandle" => {
                self.events.remove(&args[0]);
                1
            }
            "WaitForSingleObject" => {
                for turn in 0..2 {
                    if let Some((set @ true, stays)) = self.events.get_mut(&args[0]) {
                        *set = *stays;
                        return 0;
                    }
                    self.waits += 1;
                    if turn == 0 {
                        if let Some(mut other) = self.waiting.take() {
                            other(self);
                            self.waiting.get_or_insert(other);
                        }
                    }
                }
                0x102
            }
            "ReleaseSemaphore" => {
                self.released.push(args[0]);
                1
            }
            "PostMessageW" => {
                assert_eq!(args[0], WINDOW);
                self.posted.push_back((args[2], args[3]));
                1
            }
            "IsWindow" => u64::from(args[0] == WINDOW),
            "Sleep" => {
                self.now += args[0] as i64 * 10_000;
                0
            }
            _ => panic!("{name}"),
        }
    }

    /// The interface of a filter an address is, if it is one.
    fn whose(&self, object: u64) -> Option<(usize, Kinds)> {
        let from = object.checked_sub(self.face(0, Kinds::Filter))?;
        let (index, at) = ((from / EACH) as usize, from % EACH);
        (index < self.filters.len()).then(|| (index, KINDS[(at / FACE) as usize]))
    }

    fn write(&mut self, index: usize, part: &str, text: &str) {
        // (The probe calls every pin the source's or the renderer's.)
        let f = &self.filters[index];
        let label = if part.is_empty() { f.label } else if f.renderer { "ren" } else { "src" };
        self.log.push(format!("    {label}{part} {text}"));
    }

    /// IUnknown's methods: one count for all of a filter's interfaces.
    fn unknown(&mut self, index: usize, kind: Kinds, slot: u64, a: &[u64]) -> u32 {
        if slot != 0 {
            let step = if slot == 1 { 1 } else { -1 };
            let refs = &mut self.filters[index].refs;
            *refs += step;
            assert!(*refs > 0, "{} let go too often", self.filters[index].label);
            return self.filters[index].refs as u32;
        }
        let iid = self.read_bytes_at(a[0], 16).unwrap();
        let is = |text: &str| iid == guid_bytes(text);
        let f = self.filters[index].clone();
        let pin = kind == Kinds::Pin;
        let found = if is(iface::IID_IUNKNOWN) {
            Some(if pin { Kinds::Pin } else { Kinds::Filter })
        } else if is(iface::IID_IMEDIA_SEEKING) && f.has_seek && pin != f.renderer {
            Some(Kinds::Seek)
        } else if is(iface::IID_IAM_FILTER_MISC_FLAGS) && f.has_misc && !pin {
            Some(Kinds::Misc)
        } else if is(iface::IID_IREFERENCE_CLOCK) && f.has_clock && !pin {
            Some(Kinds::Clock)
        } else if is(iface::IID_IBASIC_AUDIO) && f.has_audio && !pin {
            Some(Kinds::Audio)
        } else {
            None
        };
        let face = found.map_or(0, |kind| self.face(index, kind));
        self.put_ptr(a[1], face);
        self.filters[index].refs += i64::from(face != 0);
        if face != 0 { S_OK } else { E_NOINTERFACE }
    }

    fn method(&mut self, index: usize, kind: Kinds, slot: u64, a: &[u64]) -> u32 {
        if slot < 3 {
            return self.unknown(index, kind, slot, a);
        }
        let wide = |at: usize| if self.ptr_size() == 4 { a[at] | a[at + 1] << 32 } else { a[at] };
        match (kind, slot) {
            (Kinds::Filter, 4) => {
                self.write(index, "", "Stop");
                self.filters[index].state = 0;
                S_OK
            }
            (Kinds::Filter, 5) => {
                self.write(index, "", "Pause");
                self.filters[index].state = 1;
                self.filters[index].pause_answer
            }
            (Kinds::Filter, 6) => {
                let start = wide(0) as i64;
                self.write(index, "", "Run");
                self.filters[index].state = 2;
                self.filters[index].ran = start;
                S_OK
            }
            (Kinds::Filter, 7) => {
                self.put_u32(a[1], self.filters[index].state);
                self.filters[index].state_answer
            }
            (Kinds::Filter, 8) => {
                let clock = match a[0] {
                    0 => "NULL",
                    at if at == self.face(index, Kinds::Clock) => "own",
                    _ => "other",
                };
                self.write(index, "", &format!("SetSyncSource {clock}"));
                self.filters[index].sync = a[0];
                S_OK
            }
            (Kinds::Filter, 10) => {
                self.filters[index].listed = false;
                self.filters[index].refs += 1;
                self.put_ptr(a[0], self.face(index, Kinds::EnumPins));
                S_OK
            }
            (Kinds::Filter, 13) => {
                let name = match a[1] {
                    0 => "(null)".to_owned(),
                    at => crate::win32::oleaut::abi::Mem::new(self.ctx, self).wide(at).map(|w| String::from_utf16_lossy(&w)).unwrap(),
                };
                let graph = if a[0] == 0 { "NULL" } else { "graph" };
                self.write(index, "", &format!("JoinFilterGraph {graph} {name}"));
                S_OK
            }
            (Kinds::EnumPins, 3) => {
                if core::mem::replace(&mut self.filters[index].listed, true) {
                    return S_FALSE;
                }
                self.filters[index].refs += 1;
                self.put_ptr(a[1], self.face(index, Kinds::Pin));
                S_OK
            }
            (Kinds::Misc, 3) => u32::from(self.filters[index].renderer),
            (Kinds::Clock, 3) => {
                self.put_u64(a[0], self.now as u64);
                S_OK
            }
            (Kinds::Audio, 7) => {
                self.filters[index].volume = a[0] as u32;
                S_OK
            }
            (Kinds::Audio, 8) => {
                self.put_u32(a[0], self.filters[index].volume);
                S_OK
            }
            (Kinds::Pin, _) => self.pin(index, slot, a),
            (Kinds::Seek, _) => self.seek(index, slot, a, slot == 17),
            _ => E_NOTIMPL,
        }
    }

    fn pin(&mut self, index: usize, slot: u64, a: &[u64]) -> u32 {
        let own = self.face(index, Kinds::Pin);
        let f = self.filters[index].clone();
        let hold = |world: &mut World, pin: u64, step: i64| {
            if let Some((other, _)) = world.whose(pin) {
                world.filters[other].refs += step;
            }
        };
        match slot {
            3 => {
                self.write(index, ".pin", if a[1] == 0 { "Connect type=NULL" } else { "Connect type=given" });
                let (peer, _) = self.whose(a[0]).unwrap();
                let hr = self.pin(peer, 4, &[own, a[1]]);
                if hr == S_OK {
                    self.filters[index].peer = a[0];
                    hold(self, a[0], 1);
                }
                hr
            }
            4 => {
                self.write(index, ".pin", "ReceiveConnection");
                if f.peer != 0 {
                    return 0x8004_0204; // VFW_E_ALREADY_CONNECTED
                }
                if f.receive == S_OK {
                    self.filters[index].peer = a[0];
                    hold(self, a[0], 1);
                }
                f.receive
            }
            5 => {
                self.write(index, ".pin", "Disconnect");
                self.filters[index].peer = 0;
                hold(self, f.peer, -1);
                if f.peer == 0 { S_FALSE } else { S_OK }
            }
            6 => {
                self.put_ptr(a[0], f.peer);
                hold(self, f.peer, 1);
                if f.peer == 0 { 0x8004_0209 } else { S_OK }
            }
            8 => {
                self.filters[index].refs += 1;
                self.put_ptr(a[0], self.face(index, Kinds::Filter));
                S_OK
            }
            9 => {
                self.put_u32(a[0], u32::from(!f.renderer));
                S_OK
            }
            _ => E_NOTIMPL,
        }
    }

    fn seek(&mut self, index: usize, slot: u64, a: &[u64], rate: bool) -> u32 {
        if rate {
            let bits = if self.ptr_size() == 4 { a[0] | a[1] << 32 } else { a[0] };
            self.write(index, "", &format!("seek SetRate {}", f64::from_bits(bits)));
            return S_OK;
        }
        let f = self.filters[index].clone();
        match slot {
            3 => self.put_u32(a[0], 0x17F),
            5 => return if self.read_bytes_at(a[0], 16).unwrap() == guid_bytes("7B785574-8C82-11CF-BC0C-00AA00AC74F6") { S_OK } else { S_FALSE },
            10 => self.put_u64(a[0], f.duration as u64),
            11 => self.put_u64(a[0], f.stop as u64),
            14 => {
                let (at, stop) = (self.u64(a[0]) as i64, self.u64(a[2]) as i64);
                let hex = |flags: u64| if flags == 0 { "0".to_owned() } else { format!("{flags:#x}") };
                self.write(index, "", &format!("seek SetPositions {at} {} {stop} {}", hex(a[1]), hex(a[3])));
                if a[1] & 3 != 0 {
                    self.filters[index].now = at;
                }
                if a[3] & 3 != 0 {
                    self.filters[index].stop = stop;
                }
            }
            16 => {
                self.put_u64(a[0], 0);
                self.put_u64(a[1], f.duration as u64);
            }
            18 => self.put_u64(a[0], 1f64.to_bits()),
            19 => self.put_u64(a[0], 0),
            _ => return E_NOTIMPL,
        }
        S_OK
    }

    fn guest(&mut self, function: u64, args: &[u64]) -> Option<u64> {
        let index = function.checked_sub(u64::from(DYNAMIC)).map(|from| from as usize / crate::kernel::iat::THUNK_STRIDE as usize);
        if let Some((_, name)) = index.and_then(|index| self.ctx.shared.borrow().dynamic_imports.get(index).cloned()) {
            return Some(self.function(&name, args));
        }
        if let Some(name) = u32::try_from(function).ok().and_then(|at| self.names.get(&at)).cloned() {
            let ctx = self.ctx;
            return super::call(ctx, self, &name, args).map(|outcome| u64::from(outcome.value));
        }
        let from = function.checked_sub(CODE)?;
        let (index, kind) = self.whose(args[0]).unwrap_or_else(|| panic!("a call of {function:#x} on {:#x}", args[0]));
        assert_eq!(KINDS[(from / TABLE) as usize], kind);
        Some(u64::from(self.method(index, kind, from % TABLE, &args[1..])))
    }

    /// The log since the last look.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
}

/// The HRESULT as the probe prints it.
pub fn hex(hr: u32) -> String {
    if hr == 0 { "0".to_owned() } else { format!("{hr:#x}") }
}

/// The lines Windows printed (`testdata/NAME`), without the attribution
/// at its head, the times and the mark of another thread.
pub fn kept(text: &str) -> Vec<String> {
    let lines = text.lines().filter(|line| !line.starts_with('#') && !line.is_empty());
    lines.map(|line| line.split(" start-now=").next().unwrap().replace("* ", " ")).collect()
}

/// The two compared, the first difference with what is before it.
pub fn assert_same(ours: &[String], windows: &[String]) {
    for (at, windows_line) in windows.iter().enumerate() {
        let line = ours.get(at).map_or("(nothing)", String::as_str);
        assert_eq!(line, windows_line, "line {at}, after {:#?}", &windows[at.saturating_sub(6)..at]);
    }
    assert_eq!(ours.len(), windows.len(), "more: {:#?}", &ours[windows.len()..]);
}

impl GuestMemory for World<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        if va < HIGH { self.memory.read_bytes(va as u32, len) } else { self.high.read_bytes((va - HIGH) as u32, len) }
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        if va < HIGH { self.memory.write_bytes(va as u32, bytes) } else { self.high.write_bytes((va - HIGH) as u32, bytes) }
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
    fn current_thread(&self) -> u32 {
        1
    }
    fn create_thread(&mut self, entry: u32, param: u32, _stack_size: u32) -> Option<u32> {
        self.threads.push((entry, param));
        Some(9)
    }
    fn call_guest_at(&mut self, function: u64, args: &[u64]) -> Option<u64> {
        self.guest(function, args)
    }
    fn call_guest_float(&mut self, function: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        assert_eq!((self.ptr_size(), args.len()), (8, floats.len()));
        self.guest(function, args).map(|value| (value, 0))
    }
}
