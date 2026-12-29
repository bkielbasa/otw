//! DirectShow (QUARTZ.DLL): the filter graph manager and the objects
//! filters are built on (#2756).
//!
//! OTW has no filters of its own, no decoder and no renderer: a player
//! that brings its own (MPC-HC with the LAV filters) adds and connects
//! them, and OTW does what is between them:
//!
//! - [`graph`]: `CLSID_FilterGraph`, which holds the filters and connects
//!   their pins; [`control`] runs, pauses and stops them and times them by
//!   a clock; [`events`] queues what they tell; [`seeking`] asks and moves
//!   their renderers; [`forward`] hands the volume, the video's size and
//!   its window to the filter that has them.
//! - [`alloc`]: `CLSID_MemoryAllocator`, the buffers the filters pass on.
//! - [`clock`]: `CLSID_SystemClock`, the clock of a graph without one.
//! - [`pass`]: `CLSID_SeekingPassThru`, a filter's seeking handed on to
//!   the filter before it.
//! - [`mapper`]: `CLSID_FilterMapper2`, which knows no filters, as OTW
//!   registers none.
//!
//! Every answer and the order of the calls into the filters are Windows'
//! (`scripts/windows-oracle/graph2756.cpp`, kept in `testdata/`), but for
//! what a comment here says otherwise.
//!
//! For 64-bit programs and 32-bit ones. Every class can be aggregated
//! (MPC-HC's own graph manager aggregates the filter graph): the methods
//! of IUnknown on an aggregated object's interfaces are the outer
//! object's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::nt6::classobj::Class;
use crate::win32::oleaut::abi::{decode, slots32, Mem, Raw};
use crate::win32::winrt::guid_bytes;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

pub mod alloc;
pub mod clock;
pub mod control;
pub mod events;
pub mod forward;
pub mod graph;
mod guest;
pub mod iface;
pub mod mapper;
pub mod pass;
pub mod seeking;
pub mod worker;

use iface::Iface;

pub const S_OK: u32 = 0;
pub const S_FALSE: u32 = 1;
pub const E_NOTIMPL: u32 = 0x8000_4001;
pub const E_NOINTERFACE: u32 = 0x8000_4002;
pub const E_POINTER: u32 = 0x8000_4003;
pub const E_ABORT: u32 = 0x8000_4004;
pub const E_FAIL: u32 = 0x8000_4005;
pub const E_OUTOFMEMORY: u32 = 0x8007_000E;
pub const E_INVALIDARG: u32 = 0x8007_0057;

pub const fn failed(hr: u32) -> bool {
    hr >> 31 != 0
}

/// The classes, by CLSID, and what each makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Maker {
    Graph,
    Allocator,
    Clock,
    PassThru,
    Mapper,
}

const CLASSES: &[(&str, Maker)] = &[
    ("E436EBB3-524F-11CE-9F53-0020AF0BA770", Maker::Graph), // CLSID_FilterGraph
    ("E436EBB8-524F-11CE-9F53-0020AF0BA770", Maker::Graph), // CLSID_FilterGraphNoThread
    ("1E651CC0-B199-11D0-8212-00C04FC32C45", Maker::Allocator),
    ("E436EBB1-524F-11CE-9F53-0020AF0BA770", Maker::Clock),
    ("060AF76C-68DD-11D0-8FC1-00C04FD9189D", Maker::PassThru),
    ("CDA42200-BD88-11D0-BD4E-00A0C911CE86", Maker::Mapper),
];

fn maker(clsid: &[u8]) -> Option<Maker> {
    CLASSES.iter().find(|(text, _)| guid_bytes(text) == clsid).map(|&(_, maker)| maker)
}

pub fn is_class(clsid: &[u8]) -> bool {
    maker(clsid).is_some()
}

pub fn classes() -> impl Iterator<Item = Class> {
    CLASSES.iter().map(|(text, _)| Class::new(guid_bytes(text), "quartz.dll"))
}

/// What an object is.
#[derive(Debug)]
pub enum Body {
    Graph(Box<graph::Graph>),
    /// IEnumFilters: the filters (each held) and where it is.
    Filters { items: Vec<u64>, at: usize },
    Allocator(alloc::Allocator),
    Sample(alloc::Sample),
    Clock(clock::Clock),
    PassThru(pass::PassThru),
    Mapper,
    /// The mapper's IEnumMoniker: of nothing.
    Monikers,
}

impl Body {
    /// Its interfaces, in the order their faces lie in its block.
    fn faces(&self) -> &'static [Iface] {
        match self {
            Body::Graph(_) => &[
                Iface::Unknown,
                Iface::Graph,
                Iface::Control,
                Iface::Event,
                Iface::Position,
                Iface::Seeking,
                Iface::Audio,
                Iface::Video,
                Iface::Window,
                Iface::MediaFilter,
                Iface::Sink,
                Iface::Config,
                Iface::Version,
                Iface::Step,
            ],
            Body::Filters { .. } => &[Iface::Unknown, Iface::EnumFilters],
            Body::Allocator(_) => &[Iface::Unknown, Iface::Allocator],
            Body::Sample(_) => &[Iface::Unknown, Iface::Sample],
            Body::Clock(_) => &[Iface::Unknown, Iface::Clock],
            Body::PassThru(_) => &[Iface::Unknown, Iface::PassThru, Iface::Seeking, Iface::Position],
            Body::Mapper => &[Iface::Unknown, Iface::Mapper],
            Body::Monikers => &[Iface::Unknown, Iface::EnumMoniker],
        }
    }

    /// Whether it gives its interface `iface` now.
    fn gives(&self, iface: Iface) -> bool {
        match self {
            // (Seeking only once it knows whose, `pass qi`.)
            Body::PassThru(pass) => pass.pin != 0 || matches!(iface, Iface::Unknown | Iface::PassThru),
            _ => true,
        }
    }
}

#[derive(Debug)]
pub struct Object {
    pub refs: u32,
    /// The object that aggregates it (0: none), which it does not hold.
    outer: u64,
    pub body: Body,
}

/// A process's DirectShow objects.
#[derive(Default, Debug)]
pub struct State {
    vtables: HashMap<Iface, u32>,
    /// The interface pointers: whose, and which of its interfaces.
    faces: HashMap<u32, (u32, Iface)>,
    /// By their address, which is their own IUnknown's.
    pub objects: HashMap<u32, Object>,
    /// The threads' work (`worker`).
    pub jobs: HashMap<u32, worker::Job>,
    next_job: u32,
}

/// Every method's entry-point name, for the thunk table, and the start of
/// the threads made here.
pub fn entry_names() -> Vec<String> {
    let methods = iface::ALL.into_iter().flat_map(|iface| iface.methods().map(move |(method, _)| iface::entry_name(iface, method)));
    methods.chain([worker::ENTRY.to_owned()]).collect()
}

/// The arguments a 64-bit caller passes (`this` first).
pub fn arg_count(name: &str) -> Option<usize> {
    if name == worker::ENTRY {
        return Some(1);
    }
    iface::parse(name).map(|(_, _, spec)| 1 + spec.len())
}

/// The stack slots a 32-bit caller passes (`this` first).
pub fn arg_count32(name: &str) -> Option<usize> {
    if name == worker::ENTRY {
        return Some(1);
    }
    iface::parse(name).map(|(_, _, spec)| 1 + slots32(spec))
}

pub(super) fn tracing() -> bool {
    std::env::var_os("OTW_TRACE_COM").is_some()
}

impl Mem<'_> {
    /// `f` on the object `id`'s body (None: it is gone).
    pub(super) fn with_body<T>(&mut self, id: u32, f: impl FnOnce(&mut Body) -> T) -> Option<T> {
        let mut shared = self.ctx.shared.borrow_mut();
        shared.ext.get_mut::<State>().objects.get_mut(&id).map(|object| f(&mut object.body))
    }

    /// A new object with one reference, which its maker has (0: no memory).
    pub(super) fn new_object(&mut self, body: Body, outer: u64) -> u32 {
        let faces = body.faces();
        let id = self.alloc(faces.len() as u32 * 2 * self.ptr) as u32;
        if id == 0 {
            return 0;
        }
        for (index, &iface) in faces.iter().enumerate() {
            let table = self.vtable(iface);
            let at = id + index as u32 * 2 * self.ptr;
            self.put_ptr(u64::from(at), u64::from(table));
            self.ctx.shared.borrow_mut().ext.get_mut::<State>().faces.insert(at, (id, iface));
        }
        self.ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(id, Object { refs: 1, outer, body });
        id
    }

    fn vtable(&mut self, iface: Iface) -> u32 {
        if let Some(&table) = self.ctx.shared.borrow().ext.get::<State>().vtables.get(&iface) {
            return table;
        }
        let table = self.alloc(iface.methods().count() as u32 * self.ptr) as u32;
        for (slot, (method, _)) in iface.methods().enumerate() {
            let function = self.ctx.builtin_proc(&iface::entry_name(iface, method));
            self.put_ptr(u64::from(table) + slot as u64 * u64::from(self.ptr), u64::from(function));
        }
        self.ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(iface, table);
        table
    }

    /// Where the object's interface `iface` is (0: it has none such).
    pub(super) fn face(&mut self, id: u32, iface: Iface) -> u64 {
        let index = self.with_body(id, |body| body.faces().iter().position(|&f| f == iface && body.gives(f))).flatten();
        index.map_or(0, |index| u64::from(id + index as u32 * 2 * self.ptr))
    }

    /// The object an interface pointer of OTW's belongs to.
    pub(super) fn ours(&self, pointer: u64) -> Option<u32> {
        let at = u32::try_from(pointer).ok()?;
        self.ctx.shared.borrow().ext.get::<State>().faces.get(&at).map(|&(id, _)| id)
    }

    /// The object's own QueryInterface.
    fn query_own(&mut self, id: u32, iid: &[u8], out: u64) -> u32 {
        if out == 0 {
            return E_POINTER;
        }
        let found = self.with_body(id, |body| body.faces().iter().copied().find(|&face| face.answers(iid) && body.gives(face))).flatten();
        let Some(iface) = found else {
            if tracing() {
                eprintln!("[quartz] {id:#x} has no {}", crate::win32::shell::guid_text(iid));
            }
            self.put_ptr(out, 0);
            return E_NOINTERFACE;
        };
        let face = self.face(id, iface);
        self.put_ptr(out, face);
        // (A reference of the interface asked for: the outer object's,
        // unless it is the object's own IUnknown.)
        let outer = self.outer(id);
        if iface == Iface::Unknown || outer == 0 {
            self.hold(id);
        } else {
            self.add_ref(outer);
        }
        S_OK
    }

    fn outer(&self, id: u32) -> u64 {
        self.ctx.shared.borrow().ext.get::<State>().objects.get(&id).map_or(0, |object| object.outer)
    }

    /// One more reference to an object of OTW's own.
    pub(super) fn hold(&mut self, id: u32) -> u32 {
        let mut shared = self.ctx.shared.borrow_mut();
        shared.ext.get_mut::<State>().objects.get_mut(&id).map_or(0, |object| {
            object.refs += 1;
            object.refs
        })
    }

    /// One reference fewer; with the last the object goes.
    pub(super) fn let_go(&mut self, id: u32) -> u32 {
        let left = {
            let mut shared = self.ctx.shared.borrow_mut();
            let Some(object) = shared.ext.get_mut::<State>().objects.get_mut(&id) else { return 0 };
            object.refs = object.refs.saturating_sub(1);
            if object.refs == 0 && matches!(object.body, Body::Graph(_)) {
                // (Taking it apart calls the filters, which may take and
                // let go the graph: it goes once.)
                object.refs = 1 << 30;
                0
            } else {
                object.refs
            }
        };
        if left != 0 {
            return left;
        }
        // A sample goes back to its allocator, others are taken apart.
        if alloc::sample_released(self, id) {
            return 0;
        }
        graph::take_apart(self, id);
        self.forget(id);
        0
    }

    /// The object gone: its interface pointers are nobody's.
    pub(super) fn forget(&mut self, id: u32) {
        let object = {
            let mut shared = self.ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<State>();
            state.faces.retain(|_, face| face.0 != id);
            state.objects.remove(&id)
        };
        let Some(object) = object else { return };
        match object.body {
            Body::Filters { items, .. } => {
                for filter in items {
                    self.release(filter);
                }
            }
            Body::Allocator(allocator) => alloc::dropped(self, allocator),
            Body::Clock(clock) => clock::dropped(self, clock),
            _ => {}
        }
        self.free(u64::from(id));
    }
}

/// CoCreateInstance of one of the classes, for the object `outer` that
/// aggregates it (0: none).
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u64, iid: &[u8], out: u64) -> Option<u32> {
    let maker = maker(clsid)?;
    let mem = &mut Mem::new(ctx, memory);
    if out == 0 {
        return Some(E_POINTER);
    }
    mem.put_ptr(out, 0);
    // (An aggregated object is asked for as IUnknown alone.)
    if outer != 0 && !Iface::Unknown.answers(iid) {
        return Some(E_NOINTERFACE);
    }
    let body = match maker {
        Maker::Graph => Body::Graph(Box::new(graph::Graph::new(mem))),
        Maker::Allocator => Body::Allocator(alloc::Allocator::new(mem)),
        Maker::Clock => Body::Clock(clock::Clock::default()),
        Maker::PassThru => Body::PassThru(pass::PassThru::default()),
        Maker::Mapper => Body::Mapper,
    };
    let id = mem.new_object(body, outer);
    if id == 0 {
        return Some(E_OUTOFMEMORY);
    }
    let hr = mem.query_own(id, iid, out);
    mem.let_go(id);
    if tracing() {
        eprintln!("[quartz] {maker:?} made{}: {hr:#x}", if outer != 0 { ", aggregated" } else { "" });
    }
    Some(hr)
}

/// A method called, its arguments as the caller passed them (`this`
/// first).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    if name == worker::ENTRY {
        worker::run(&mut Mem::new(ctx, memory), args.first().copied().unwrap_or(0) as u32);
        return Some(ApiOutcome::wide(0, 1));
    }
    let (iface, method, spec) = iface::parse(name)?;
    let whole = format!("p{spec}");
    let (count, a) = if memory.ptr_size() == 4 {
        let slots: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
        (1 + slots32(spec), decode(&whole, Raw::Slots(&slots), memory))
    } else {
        (1 + spec.len(), decode(&whole, Raw::Wide(args), memory))
    };
    let mem = &mut Mem::new(ctx, memory);
    let value = method_call(mem, iface, method, &a);
    if !matches!(iface, Iface::Sample | Iface::Allocator | Iface::Unknown) && !matches!(method, "AddRef" | "Release" | "GetTime") && tracing() {
        eprintln!("[quartz] {}.{method}{:x?} = {value:#x}", iface.tag(), &a[1..]);
    }
    Some(ApiOutcome::wide(u64::from(value), count))
}

fn method_call(mem: &mut Mem, iface: Iface, method: &str, a: &[u64]) -> u32 {
    let face = mem.ctx.shared.borrow().ext.get::<State>().faces.get(&(a[0] as u32)).copied();
    let Some((id, _)) = face.filter(|&(_, of)| of == iface && a[0] >> 32 == 0) else {
        return E_INVALIDARG;
    };
    let args = &a[1..];
    let outer = if iface == Iface::Unknown { 0 } else { mem.outer(id) };
    match method {
        "QueryInterface" if outer != 0 => return mem.method(outer, 0, "pp", args),
        "AddRef" if outer != 0 => return mem.method(outer, 1, "", &[]),
        "Release" if outer != 0 => return mem.method(outer, 2, "", &[]),
        "QueryInterface" => {
            if args[0] == 0 {
                return E_POINTER;
            }
            let iid = mem.read(args[0], 16);
            return mem.query_own(id, &iid, args[1]);
        }
        "AddRef" => return mem.hold(id),
        "Release" => return mem.let_go(id),
        // IDispatch: these interfaces are called through their vtables;
        // scripts, which call by name, are not served.
        "GetTypeInfoCount" => {
            if args[0] == 0 {
                return E_POINTER;
            }
            mem.put_u32(args[0], 0);
            return S_OK;
        }
        "GetTypeInfo" | "GetIDsOfNames" | "Invoke" => return E_NOTIMPL,
        _ => {}
    }
    // (The object stays while a method of it runs: the graph's call its
    // filters, which may let go what holds the graph.)
    mem.hold(id);
    let passes = mem.with_body(id, |body| matches!(body, Body::PassThru(_))).unwrap_or(false);
    let value = match iface {
        _ if passes => pass::call(mem, id, iface, method, args),
        Iface::Graph => graph::call(mem, id, method, args),
        Iface::Control | Iface::MediaFilter | Iface::Step => control::call(mem, id, iface, method, args),
        Iface::Event | Iface::Sink => events::call(mem, id, method, args),
        Iface::Seeking | Iface::Position => seeking::call(mem, id, iface, method, args),
        Iface::Audio | Iface::Video | Iface::Window => forward::call(mem, id, iface, method, args),
        Iface::Config => graph::config_call(mem, id, method, args),
        Iface::Version => graph::version(mem, id, args[0]),
        Iface::EnumFilters => graph::enum_call(mem, id, method, args),
        Iface::Allocator => alloc::call(mem, id, method, args),
        Iface::Sample => alloc::sample_call(mem, id, method, args),
        Iface::Clock => clock::call(mem, id, method, args),
        Iface::Mapper | Iface::EnumMoniker => mapper::call(mem, method, args),
        Iface::Unknown | Iface::PassThru => E_NOTIMPL,
    };
    mem.let_go(id);
    value
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
