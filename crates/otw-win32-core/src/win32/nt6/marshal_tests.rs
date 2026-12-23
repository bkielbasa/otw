//! `marshal` against what Windows answered (`com1607.c` round 2, run
//! 51310164134, Server 2025 64-bit; the 32-bit and Server 2022 runs the
//! same but for the standard sizes, which count the machine's bindings).
//! The streams and objects are the program's, made here in Rust: each
//! method a fake address the memory's `call_guest_at` answers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/com1607-windows.txt");

/// The fake methods: FUNCTIONS + kind * 0x100 + slot * 8.
const FUNCTIONS: u64 = 0x7000_0000;
const STREAM: u64 = 1;
const OBJECT: u64 = 2;
const CUSTOM: u64 = 3;
const FACTORY: u64 = 4;
/// Where each kind's vtable is.
const VTABLES: u32 = 0x6000_0000;
/// The interface pointer of an object's own IMarshal: the object + this.
const MARSHAL_VIEW: u64 = 0x10;

const IID_IPERSIST: [u8; 16] = ole_guid(0x10C);
const IID_IDISPATCH: [u8; 16] = ole_guid(0x2_0400);
const CLSID_UNMARSHAL: [u8; 16] = [0x07, 0x16, 0x07, 0x16, 0x07, 0x16, 0x07, 0x16, 0x16, 0x07, 0x16, 0x07, 0x16, 0x07, 0xAA, 0x02];

#[derive(Default)]
struct Stream {
    data: Vec<u8>,
    pos: usize,
    refs: i32,
}

#[derive(Default)]
struct Object {
    refs: i32,
    /// The free-threaded marshaler it aggregates (its inner IUnknown).
    ftm: u64,
    /// Whether it has an IMarshal of its own.
    custom: bool,
    /// What its own IMarshal unmarshals to.
    target: u64,
}

/// A program's memory, streams and objects.
struct World {
    memory: Sparse,
    ctx: ApiContext,
    streams: BTreeMap<u64, Stream>,
    objects: BTreeMap<u64, Object>,
    thread: u32,
    next: u64,
    log: Vec<String>,
}

impl World {
    fn new(ptr_size: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut world = Self { memory: Sparse::new(ptr_size), ctx, streams: BTreeMap::new(), objects: BTreeMap::new(), thread: 1, next: 0x5000_0000, log: Vec::new() };
        for kind in 1..=4 {
            for slot in 0..16 {
                let at = VTABLES + kind as u32 * 0x100 + slot * ptr_size;
                world.memory.write_ptr(at, FUNCTIONS + kind * 0x100 + u64::from(slot) * 8).unwrap();
            }
        }
        world
    }

    fn place(&mut self, kind: u64) -> u64 {
        let at = self.next;
        self.next += 0x100;
        self.memory.write_ptr(at as u32, u64::from(VTABLES) + kind * 0x100).unwrap();
        at
    }

    fn stream(&mut self, data: &[u8]) -> u64 {
        let at = self.place(STREAM);
        self.streams.insert(at, Stream { data: data.to_vec(), pos: 0, refs: 1 });
        at
    }

    fn object(&mut self) -> u64 {
        let at = self.place(OBJECT);
        self.objects.insert(at, Object { refs: 1, ..Default::default() });
        at
    }

    /// An object with an IMarshal of its own.
    fn custom(&mut self, target: u64) -> u64 {
        let at = self.object();
        self.memory.write_ptr((at + MARSHAL_VIEW) as u32, u64::from(VTABLES) + CUSTOM * 0x100).unwrap();
        let object = self.objects.get_mut(&at).unwrap();
        object.custom = true;
        object.target = target;
        at
    }

    fn refs(&self, object: u64) -> i32 {
        self.objects[&object].refs
    }

    fn bytes(&self, stream: u64) -> &[u8] {
        &self.streams[&stream].data
    }

    fn pos(&self, stream: u64) -> usize {
        self.streams[&stream].pos
    }

    fn rewind(&mut self, stream: u64) {
        self.streams.get_mut(&stream).unwrap().pos = 0;
    }

    fn guid(&mut self, at: u64) -> [u8; 16] {
        self.memory.read_bytes(at as u32, 16).unwrap().try_into().unwrap()
    }

    fn put(&mut self, at: u64, value: u64) {
        self.memory.write_ptr(at as u32, value).unwrap();
    }

    /// QueryInterface of a fake object.
    fn query(&mut self, this: u64, riid: u64, out: u64) -> u64 {
        let iid = self.guid(riid);
        let (ftm, custom) = (self.objects[&this].ftm, self.objects[&this].custom);
        if iid == IID_IMARSHAL && ftm != 0 {
            let ctx = self.ctx.clone();
            return call(&ctx, self, "FtmUnk_QueryInterface", &[ftm, riid, out]).unwrap();
        }
        let interface = match iid {
            IID_IUNKNOWN | IID_IPERSIST => this,
            IID_IMARSHAL if custom => this + MARSHAL_VIEW,
            _ => 0,
        };
        self.put(out, interface);
        if interface == 0 {
            return E_NOINTERFACE;
        }
        self.objects.get_mut(&this).unwrap().refs += 1;
        S_OK
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        self.memory.read_u32(at as u32).unwrap()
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
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let (kind, slot) = ((func - FUNCTIONS) >> 8, (func & 0xFF) / 8);
        let this = args[0];
        let arg = |i: usize| args.get(i).copied().unwrap_or(0);
        Some(match (kind, slot) {
            (STREAM, 1) | (STREAM, 2) => {
                let stream = self.streams.get_mut(&this)?;
                stream.refs += if slot == 1 { 1 } else { -1 };
                stream.refs as u64
            }
            // Read(buffer, count, &read), Write(buffer, count, &written)
            (STREAM, 3) => {
                let stream = self.streams.get_mut(&this)?;
                let n = (arg(2) as usize).min(stream.data.len().saturating_sub(stream.pos));
                let bytes = stream.data[stream.pos..stream.pos + n].to_vec();
                stream.pos += n;
                self.memory.write_bytes(arg(1) as u32, &bytes)?;
                if arg(3) != 0 {
                    self.memory.write_u32(arg(3) as u32, n as u32)?;
                }
                S_OK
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
                S_OK
            }
            // Seek(move, origin, &new): the move in two slots for 32-bit.
            (STREAM, 5) => {
                let (offset, origin) = if self.ptr_size() == 4 { ((arg(1) | arg(2) << 32) as i64, arg(3)) } else { (arg(1) as i64, arg(2)) };
                let stream = self.streams.get_mut(&this)?;
                let base = match origin {
                    0 => 0,
                    1 => stream.pos as i64,
                    _ => stream.data.len() as i64,
                };
                stream.pos = (base + offset) as usize;
                S_OK
            }
            (OBJECT, 0) => self.query(this, arg(1), arg(2)),
            (OBJECT, 1) | (OBJECT, 2) => {
                let object = self.objects.get_mut(&this)?;
                object.refs += if slot == 1 { 1 } else { -1 };
                object.refs as u64
            }
            // The object's own IMarshal: IUnknown its object's.
            (CUSTOM, 0) => self.query(this - MARSHAL_VIEW, arg(1), arg(2)),
            (CUSTOM, 1) | (CUSTOM, 2) => {
                let object = self.objects.get_mut(&(this - MARSHAL_VIEW))?;
                object.refs += if slot == 1 { 1 } else { -1 };
                object.refs as u64
            }
            // GetUnmarshalClass(riid, pv, context, data, flags, &clsid)
            (CUSTOM, 3) => {
                let iid = self.guid(arg(1));
                self.log.push(format!("GetUnmarshalClass iid={} ctx={} flags={}", hex(&iid), arg(3), arg(5)));
                self.memory.write_bytes(arg(6) as u32, &CLSID_UNMARSHAL)?;
                S_OK
            }
            // GetMarshalSizeMax(riid, pv, context, data, flags, &size)
            (CUSTOM, 4) => {
                self.log.push(format!("GetMarshalSizeMax ctx={} flags={}", arg(3), arg(5)));
                self.memory.write_u32(arg(6) as u32, 20)?;
                S_OK
            }
            // MarshalInterface(stream, riid, pv, context, data, flags)
            (CUSTOM, 5) => {
                let pos = self.pos(arg(1));
                self.log.push(format!("MarshalInterface pv-is-obj={} ctx={} flags={} pos={pos}", u8::from(arg(3) == this - MARSHAL_VIEW), arg(4), arg(6)));
                let stream = self.streams.get_mut(&arg(1))?;
                stream.data.extend_from_slice(b"OTW1607!");
                stream.pos += 8;
                S_OK
            }
            // UnmarshalInterface(stream, riid, &out), ReleaseMarshalData(stream)
            (CUSTOM, 6) | (CUSTOM, 7) => {
                let stream = self.streams.get_mut(&arg(1))?;
                let read = String::from_utf8_lossy(&stream.data[stream.pos..stream.pos + 8]).into_owned();
                stream.pos += 8;
                if slot == 7 {
                    self.log.push(format!("ReleaseMarshalData read={read}"));
                    return Some(S_OK);
                }
                let iid = self.guid(arg(2));
                self.log.push(format!("UnmarshalInterface read={read} iid={}", hex(&iid)));
                let target = self.objects[&(this - MARSHAL_VIEW)].target;
                self.query(target, arg(2), arg(3))
            }
            (FACTORY, 0) => {
                self.put(arg(2), this);
                S_OK
            }
            (FACTORY, 1) | (FACTORY, 2) => 1,
            // CreateInstance(outer, riid, &out): the unmarshaler's IMarshal.
            (FACTORY, 3) => {
                let iid = self.guid(arg(2));
                self.log.push(format!("factory CreateInstance iid={}", hex(&iid)));
                let unmarshaler = self.objects.iter().find(|(_, o)| o.custom && o.target != 0).map(|(&at, _)| at)?;
                self.objects.get_mut(&unmarshaler)?.refs += 1;
                self.put(arg(3), unmarshaler + MARSHAL_VIEW);
                S_OK
            }
            _ => panic!("no fake method {kind}:{slot}"),
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

const IID_AT: u64 = 0x100;
const OUT: u64 = 0x180;
const SIZE: u64 = 0x1C0;

/// The world with IIDs written: IUnknown, IPersist, IDispatch, IID_NULL,
/// IMarshal at IID_AT + 16 * index.
fn world(ptr_size: u32) -> World {
    let mut world = World::new(ptr_size);
    for (index, iid) in [IID_IUNKNOWN, IID_IPERSIST, IID_IDISPATCH, [0; 16], IID_IMARSHAL].iter().enumerate() {
        world.memory.write_bytes(IID_AT as u32 + 16 * index as u32, iid).unwrap();
    }
    world
}

fn iid(index: u64) -> u64 {
    IID_AT + 16 * index
}

const UNKNOWN: u64 = 0;
const PERSIST: u64 = 1;
const DISPATCH: u64 = 2;
const NULL_IID: u64 = 3;

fn co(world: &mut World, name: &str, args: &[u64]) -> u64 {
    let ctx = world.ctx.clone();
    assert_eq!(arg_count(name), Some(args.len()), "{name}");
    super::super::call(&ctx, world, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

fn init(world: &mut World) {
    world.ctx.shared.borrow_mut().nt.apartments.insert(world.thread, 0);
}

fn out(world: &mut World) -> u64 {
    world.memory.read_ptr(OUT as u32).unwrap()
}

/// The probe's line `prefix`, without what OTW does not answer alike (the
/// references the standard marshal holds) or what differs each run.
fn windows(prefix: &str) -> String {
    let line = WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"));
    line.split(' ').filter(|w| !w.starts_with("refs") && !w.starts_with("bytes")).collect::<Vec<_>>().join(" ")
}

fn unmarshal_line(world: &mut World, label: &str, stream: u64, wanted: u64, object: u64) -> String {
    world.put(OUT, 0xAAAA);
    let hr = co(world, "CoUnmarshalInterface", &[stream, iid(wanted), OUT]);
    let p = match out(world) {
        0xAAAA => "untouched",
        0 => "null",
        p if p == object => "obj",
        _ => "other",
    };
    let line = format!("msh {label} unmarshal hr={hr:08x} p={p} pos={}", world.pos(stream));
    if hr == S_OK {
        let got = out(world);
        world.objects.get_mut(&got).unwrap().refs -= 1;
    }
    line
}

#[test]
fn an_interface_is_marshalled_and_unmarshalled_in_the_process_as_on_windows() {
    for ptr_size in [8, 4] {
        let mut w = world(ptr_size);
        let object = w.object();
        // Outside any apartment: CO_E_NOTINITIALIZED, nothing written,
        // the size 0.
        let stream = w.stream(&[]);
        assert_eq!(co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, 0]), CO_E_NOTINITIALIZED);
        assert!(w.bytes(stream).is_empty());
        w.memory.write_u32(SIZE as u32, 0xAAAA).unwrap();
        assert_eq!(co(&mut w, "CoGetMarshalSizeMax", &[SIZE, iid(UNKNOWN), object, 3, 0, 0]), CO_E_NOTINITIALIZED);
        assert_eq!(w.u32_at(SIZE), 0);
        init(&mut w);
        // The sizes, whatever the interface.
        for (label, which, context, flags) in [("unk-inproc", UNKNOWN, 3, 0), ("unk-local", UNKNOWN, 0, 0), ("unk-nosharedmem", UNKNOWN, 1, 0), ("unk-machine", UNKNOWN, 2, 0), ("dispatch-inproc", DISPATCH, 3, 0), ("unk-tablestrong", UNKNOWN, 3, 1)] {
            w.memory.write_u32(SIZE as u32, 0xAAAA).unwrap();
            let hr = co(&mut w, "CoGetMarshalSizeMax", &[SIZE, iid(which), object, context, 0, flags]);
            let size = w.u32_at(SIZE);
            assert_eq!(format!("msh {label} sizemax ctx={context} flags={flags} hr={hr:08x} size={size}"), windows(&format!("msh {label} sizemax")));
        }
        for (label, unknown, context) in [("null-unk", 0, 3), ("bad-ctx", object, 7)] {
            w.memory.write_u32(SIZE as u32, 0xAAAA).unwrap();
            let hr = co(&mut w, "CoGetMarshalSizeMax", &[SIZE, iid(UNKNOWN), unknown, context, 0, 0]);
            assert_eq!(format!("msh {label} sizemax ctx={context} flags=0 hr={hr:08x} size={}", w.u32_at(SIZE)), windows(&format!("msh {label} sizemax")));
        }
        assert_eq!(co(&mut w, "CoGetMarshalSizeMax", &[0, iid(UNKNOWN), object, 3, 0, 0]), E_INVALIDARG);

        // Normal: had once, then not connected; its OBJREF's fixed parts
        // as Windows writes them.
        let stream = w.stream(&[]);
        assert_eq!(co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, 0]), S_OK);
        let bytes = w.bytes(stream).to_vec();
        assert_eq!(bytes.len(), 68);
        let fixed = WINDOWS.lines().find(|l| l.starts_with("msh normal marshal")).unwrap().split("bytes(68)=").nth(1).unwrap().to_owned();
        assert_eq!(hex(&bytes[..32]), fixed, "MEOW, standard, IPersist, flags 0, five references");
        assert_eq!(&bytes[64..], &[0; 4], "no string bindings");
        assert_eq!(w.refs(object), 2, "the marshal holds one");
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "normal-1", stream, PERSIST, object), windows("msh normal-1 unmarshal"));
        assert_eq!(w.refs(object), 1, "the marshal's reference gone with it");
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "normal-2", stream, PERSIST, object), windows("msh normal-2 unmarshal"));

        // As another interface, one it lacks (the marshal had all the
        // same), and as IID_NULL: the marshalled one.
        let stream = w.stream(&[]);
        co(&mut w, "CoMarshalInterface", &[stream, iid(UNKNOWN), object, 3, 0, 0]);
        assert_eq!(hex(&w.bytes(stream)[..32]), WINDOWS.lines().find(|l| l.starts_with("msh as-unk marshal")).unwrap().split("bytes(68)=").nth(1).unwrap());
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "as-unk-to-dispatch", stream, DISPATCH, object), windows("msh as-unk-to-dispatch unmarshal"));
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "as-unk-to-dispatch-again", stream, UNKNOWN, object), windows("msh as-unk-to-dispatch-again unmarshal"));
        let stream = w.stream(&[]);
        co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, 0]);
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "as-persist-to-null", stream, NULL_IID, object), windows("msh as-persist-to-null unmarshal"));
        let stream = w.stream(&[]);
        co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 0, 0, 0]);
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "local", stream, PERSIST, object), windows("msh local unmarshal"));
        assert_eq!(w.refs(object), 1);

        // Released unread, then had: not connected; released again: fine.
        let stream = w.stream(&[]);
        co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, 0]);
        w.rewind(stream);
        let hr = co(&mut w, "CoReleaseMarshalData", &[stream]);
        assert_eq!(format!("msh release releasedata hr={hr:08x} pos={}", w.pos(stream)), windows("msh release releasedata"));
        assert_eq!(w.refs(object), 1);
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "release-after", stream, PERSIST, object), windows("msh release-after unmarshal"));
        w.rewind(stream);
        assert_eq!(format!("msh release releasedata-again hr={:08x}", co(&mut w, "CoReleaseMarshalData", &[stream])), windows("msh release releasedata-again"));

        // Table strong and weak: had any number of times until released.
        for (label, flags) in [("strong", 1), ("weak", 2)] {
            let stream = w.stream(&[]);
            co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, flags]);
            assert_eq!(hex(&w.bytes(stream)[..32]), WINDOWS.lines().find(|l| l.starts_with(&format!("msh {label} marshal"))).unwrap().split("bytes(68)=").nth(1).unwrap());
            for round in 1..=2 {
                w.rewind(stream);
                assert_eq!(unmarshal_line(&mut w, &format!("{label}-{round}"), stream, PERSIST, object), windows(&format!("msh {label}-{round} unmarshal")));
            }
            w.rewind(stream);
            assert_eq!(co(&mut w, "CoReleaseMarshalData", &[stream]), S_OK);
            assert_eq!(w.refs(object), 1);
            w.rewind(stream);
            assert_eq!(unmarshal_line(&mut w, &format!("{label}-after"), stream, PERSIST, object), windows(&format!("msh {label}-after unmarshal")));
        }
    }
}

#[test]
fn marshalling_refuses_what_windows_refuses() {
    let mut w = world(8);
    let object = w.object();
    init(&mut w);
    let stream = w.stream(&[]);
    for (label, stream, which, object, context, flags) in [("noiface", stream, DISPATCH, object, 3, 0), ("badflags", stream, UNKNOWN, object, 3, 0x100), ("badctx", stream, UNKNOWN, object, 9, 0)] {
        let hr = co(&mut w, "CoMarshalInterface", &[stream, iid(which), object, context, 0, flags]);
        assert_eq!(format!("msh {label} marshal ctx={context} flags={flags} hr={hr:08x} pos=0->{}", w.pos(stream)), windows(&format!("msh {label} marshal")));
    }
    assert_eq!(co(&mut w, "CoMarshalInterface", &[0, iid(UNKNOWN), object, 3, 0, 0]), E_INVALIDARG);
    assert_eq!(co(&mut w, "CoMarshalInterface", &[stream, iid(UNKNOWN), 0, 3, 0, 0]), E_INVALIDARG);
    assert_eq!(co(&mut w, "CoUnmarshalInterface", &[0, iid(UNKNOWN), OUT]), E_INVALIDARG);
    assert_eq!(w.refs(object), 1);
    // A NULL out pointer: nothing read.
    co(&mut w, "CoMarshalInterface", &[stream, iid(UNKNOWN), object, 3, 0, 0]);
    w.rewind(stream);
    let hr = co(&mut w, "CoUnmarshalInterface", &[stream, iid(UNKNOWN), 0]);
    assert_eq!(format!("msh nullppv unmarshal hr={hr:08x} pos={}", w.pos(stream)), windows("msh nullppv unmarshal"));
    // What is no OBJREF: too short, not MEOW, an unknown kind.
    let mut meow_bad = b"MEOW\x09\0\0\0".to_vec();
    meow_bad.extend_from_slice(&[0; 64]);
    let mut meow_short = b"MEOW\x01\0\0\0".to_vec();
    meow_short.extend_from_slice(&[0; 16]);
    for (label, bytes) in [("empty", vec![]), ("zeros", vec![0; 64]), ("meow-flags9", meow_bad), ("meow-short", meow_short.clone())] {
        let stream = w.stream(&bytes);
        assert_eq!(unmarshal_line(&mut w, label, stream, UNKNOWN, object), windows(&format!("msh {label} unmarshal")));
    }
    for (label, bytes) in [("meow-short", meow_short), ("empty", vec![])] {
        let stream = w.stream(&bytes);
        assert_eq!(format!("msh {label} releasedata hr={:08x}", co(&mut w, "CoReleaseMarshalData", &[stream])), windows(&format!("msh {label} releasedata")));
    }
    // Another process's OBJREF: not connected here.
    let stream = w.stream(&[]);
    co(&mut w, "CoMarshalInterface", &[stream, iid(UNKNOWN), object, 3, 0, 0]);
    w.streams.get_mut(&stream).unwrap().data[32] ^= 1;
    w.rewind(stream);
    assert_eq!(co(&mut w, "CoUnmarshalInterface", &[stream, iid(UNKNOWN), OUT]), CO_E_OBJNOTCONNECTED);
}

#[test]
fn an_interface_goes_to_another_thread_in_a_stream() {
    let mut w = world(8);
    let object = w.object();
    init(&mut w);
    // (CreateStreamOnHGlobal's stream is the program's here.)
    let stream = w.stream(&[]);
    assert_eq!(in_thread_stream(&w.ctx.clone(), &mut w, stream, iid(PERSIST), object, OUT), S_OK);
    assert_eq!((out(&mut w), w.pos(stream)), (stream, 0), "given back at its start");
    // Another thread, in the multithreaded apartment: a proxy (Windows'
    // `p=other`, #1622) holding the marshal's reference, the stream
    // released.
    w.thread = 2;
    w.ctx.shared.borrow_mut().nt.apartments.insert(2, 1);
    assert_eq!(co(&mut w, "CoGetInterfaceAndReleaseStream", &[stream, iid(PERSIST), OUT]), S_OK);
    assert_ne!(out(&mut w), object);
    let p = out(&mut w);
    assert_eq!(super::super::proxy::get(&w.ctx, p).map(|p| (p.real, p.owner)), Some((object, 1)));
    assert_eq!(w.streams[&stream].refs, 0);
    assert_eq!(w.refs(object), 2, "the proxy's reference");
    // An interface it lacks: no stream.
    let stream = w.stream(&[]);
    assert_eq!(in_thread_stream(&w.ctx.clone(), &mut w, stream, iid(DISPATCH), object, OUT), E_NOINTERFACE);
    assert_eq!(w.streams[&stream].refs, 0);
    assert_eq!(co(&mut w, "CoMarshalInterThreadInterfaceInStream", &[iid(PERSIST), object, 0]), E_INVALIDARG);
    assert_eq!(co(&mut w, "CoGetInterfaceAndReleaseStream", &[0, iid(PERSIST), OUT]), E_INVALIDARG);
    // A thread outside any apartment, none multithreaded: not
    // initialised, the marshal kept.
    let mut w = world(8);
    let object = w.object();
    init(&mut w);
    let stream = w.stream(&[]);
    in_thread_stream(&w.ctx.clone(), &mut w, stream, iid(PERSIST), object, OUT);
    w.thread = 3;
    assert_eq!(co(&mut w, "CoGetInterfaceAndReleaseStream", &[stream, iid(PERSIST), OUT]), CO_E_NOTINITIALIZED);
    assert_eq!((out(&mut w), w.refs(object)), (0, 2));
}

#[test]
fn an_object_with_its_own_imarshal_is_marshalled_through_it() {
    for ptr_size in [8, 4] {
        let mut w = world(ptr_size);
        let target = w.object();
        let object = w.custom(0);
        let unmarshaler = w.custom(target);
        init(&mut w);
        // Its class registered (CoRegisterClassObject's list).
        let factory = w.place(FACTORY);
        w.ctx.shared.borrow_mut().class_objects.push(crate::win32::com::ClassObject { clsid: CLSID_UNMARSHAL, object: factory, cookie: 1 });
        let hr = co(&mut w, "CoGetMarshalSizeMax", &[SIZE, iid(PERSIST), object, 3, 0, 0]);
        assert_eq!(format!("cm sizemax hr={hr:08x} size={}", w.u32_at(SIZE)), windows("cm sizemax"));
        let stream = w.stream(&[]);
        w.log.clear();
        let hr = co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, 0]);
        assert_eq!(hr, S_OK);
        let kept = WINDOWS.lines().find(|l| l.starts_with("cm marshal hr")).unwrap().split("bytes(56)=").nth(1).unwrap();
        assert_eq!(hex(w.bytes(stream)), kept, "MEOW, custom, IPersist, the class, 0, 20, its data");
        assert_eq!(w.refs(object), 1);
        let calls: Vec<String> = WINDOWS.lines().skip_while(|l| !l.starts_with("cm sizemax")).skip(1).take(3).map(|l| l.trim_start_matches("cm  ").to_owned()).collect();
        assert_eq!(w.log, calls);
        // Unmarshalled by an instance of its class.
        w.rewind(stream);
        w.log.clear();
        let hr = co(&mut w, "CoUnmarshalInterface", &[stream, iid(PERSIST), OUT]);
        assert_eq!(format!("cm unmarshal hr={hr:08x} p={} pos={} target-refs={}", if out(&mut w) == target { "target" } else { "other" }, w.pos(stream), w.refs(target)), windows("cm unmarshal"));
        let calls: Vec<String> = WINDOWS.lines().skip_while(|l| !l.starts_with("cm marshal hr")).skip(1).take(2).map(|l| l.trim_start_matches("cm  ").to_owned()).collect();
        assert_eq!(w.log, calls);
        assert_eq!(w.refs(unmarshaler), 1, "the unmarshaler let go");
        w.rewind(stream);
        let hr = co(&mut w, "CoReleaseMarshalData", &[stream]);
        assert_eq!(format!("cm releasedata hr={hr:08x} pos={}", w.pos(stream)), windows("cm releasedata"));
        // Its class not registered: the data passed over.
        w.ctx.shared.borrow_mut().class_objects.clear();
        w.rewind(stream);
        let hr = co(&mut w, "CoUnmarshalInterface", &[stream, iid(PERSIST), OUT]);
        assert_eq!(format!("cm unmarshal-unregistered hr={hr:08x} p={} pos={}", if out(&mut w) == 0 { "null" } else { "other" }, w.pos(stream)), windows("cm unmarshal-unregistered"));
    }
}

#[test]
fn the_free_threaded_marshaler_hands_the_pointer_over_in_the_process() {
    for ptr_size in [8, 4] {
        let mut w = world(ptr_size);
        let object = w.object();
        init(&mut w);
        assert_eq!(co(&mut w, "CoCreateFreeThreadedMarshaler", &[object, 0]), E_INVALIDARG);
        assert_eq!(co(&mut w, "CoCreateFreeThreadedMarshaler", &[object, OUT]), S_OK);
        let ftm = out(&mut w);
        w.objects.get_mut(&object).unwrap().ftm = ftm;
        assert_eq!(w.refs(object), 1, "{}", windows("msh ftm create"));
        for (label, context) in [("ftm-inproc", 3), ("ftm-local", 0)] {
            let hr = co(&mut w, "CoGetMarshalSizeMax", &[SIZE, iid(PERSIST), object, context, 0, 0]);
            assert_eq!(format!("msh {label} sizemax ctx={context} flags=0 hr={hr:08x} size={}", w.u32_at(SIZE)), windows(&format!("msh {label} sizemax")));
        }
        // In the process: the class, its 28 bytes (flags, the pointer, the
        // secret); had as often as asked, each normal one letting a
        // reference go.
        let stream = w.stream(&[]);
        assert_eq!(co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, 0]), S_OK);
        let bytes = w.bytes(stream).to_vec();
        let kept = WINDOWS.lines().find(|l| l.starts_with("msh ftm marshal")).unwrap().split("bytes(76)=").nth(1).unwrap();
        assert_eq!((bytes.len(), hex(&bytes[..52])), (76, kept.to_owned()));
        assert_eq!(u64::from_le_bytes(bytes[52..60].try_into().unwrap()), object);
        assert_eq!(w.refs(object), 2);
        for round in 1..=2 {
            w.rewind(stream);
            assert_eq!(unmarshal_line(&mut w, &format!("ftm-{round}"), stream, PERSIST, object), windows(&format!("msh ftm-{round} unmarshal")));
        }
        assert_eq!(w.refs(object), 0, "as on Windows: the second had the reference the first let go");
        w.objects.get_mut(&object).unwrap().refs = 1;
        // Table strong, then released.
        let stream = w.stream(&[]);
        co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 3, 0, 1]);
        assert_eq!(hex(&w.bytes(stream)[..52]), WINDOWS.lines().find(|l| l.starts_with("msh ftm-strong marshal")).unwrap().split("bytes(76)=").nth(1).unwrap());
        for round in 1..=2 {
            w.rewind(stream);
            assert_eq!(unmarshal_line(&mut w, &format!("ftm-strong-{round}"), stream, PERSIST, object), windows(&format!("msh ftm-strong-{round} unmarshal")));
        }
        w.rewind(stream);
        assert_eq!(co(&mut w, "CoReleaseMarshalData", &[stream]), S_OK);
        assert_eq!(w.refs(object), 1);
        // Out of the process: the standard way.
        let stream = w.stream(&[]);
        co(&mut w, "CoMarshalInterface", &[stream, iid(PERSIST), object, 0, 0, 0]);
        assert_eq!(&w.bytes(stream)[..8], b"MEOW\x01\0\0\0");
        w.rewind(stream);
        assert_eq!(unmarshal_line(&mut w, "ftm-local", stream, PERSIST, object), windows("msh ftm-local unmarshal"));
        // Its classes, asked directly.
        let ctx = w.ctx.clone();
        let marshal = ftm + u64::from(ptr_size);
        let mut line = String::from("msh ftm");
        for (label, context) in [("unmarshalclass-inproc", 3), ("local", 0)] {
            let hr = call(&ctx, &mut w, "Ftm_GetUnmarshalClass", &[marshal, iid(PERSIST), object, context, 0, 0, OUT]).unwrap();
            let clsid = w.guid(OUT);
            line += &format!(" {label} hr={hr:08x} clsid={}", hex(&clsid));
        }
        assert_eq!(line, windows("msh ftm unmarshalclass-inproc"));
        // Without an outer object: its own.
        assert_eq!(co(&mut w, "CoCreateFreeThreadedMarshaler", &[0, OUT]), S_OK);
        let lone = out(&mut w);
        assert_eq!(call(&ctx, &mut w, "FtmUnk_QueryInterface", &[lone, iid(4), OUT]), Some(S_OK));
        assert_eq!(out(&mut w), lone + u64::from(ptr_size));
        assert_eq!(call(&ctx, &mut w, "Ftm_Release", &[lone + u64::from(ptr_size)]), Some(1));
        assert_eq!(call(&ctx, &mut w, "FtmUnk_Release", &[lone]), Some(0));
        assert!(!w.ctx.shared.borrow_mut().ext.get_mut::<Marshalled>().ftms.contains_key(&lone), "gone");
    }
}

#[test]
fn a_32_bit_program_reaches_the_marshalling_functions() {
    let mut w = world(4);
    let object = w.object();
    init(&mut w);
    let stream = w.stream(&[]);
    let ctx = w.ctx.clone();
    let call32 = |w: &mut World, name: &str, args: &[u32]| {
        let import = ImportName::ByName(name.into());
        assert_eq!(SystemCalls::arg_count(&ctx, "ole32.dll", &import), Some(args.len()), "{name}");
        SystemCalls::call(&ctx, w, "ole32.dll", &import, &Args::narrow(args), 0).unwrap().value
    };
    assert_eq!(call32(&mut w, "CoMarshalInterface", &[stream as u32, iid(PERSIST) as u32, object as u32, 3, 0, 0]), 0);
    w.rewind(stream);
    assert_eq!(call32(&mut w, "CoUnmarshalInterface", &[stream as u32, iid(PERSIST) as u32, OUT as u32]), 0);
    assert_eq!(out(&mut w), object);
    assert_eq!(call32(&mut w, "CoReleaseMarshalData", &[0]), E_INVALIDARG as u32);
    assert_eq!(call32(&mut w, "CoGetMarshalSizeMax", &[SIZE as u32, iid(PERSIST) as u32, object as u32, 3, 0, 0]), 0);
    assert_eq!(call32(&mut w, "CoCreateFreeThreadedMarshaler", &[0, 0]), E_INVALIDARG as u32);
    assert_eq!(call32(&mut w, "CoGetInterfaceAndReleaseStream", &[0, 0, 0]), E_INVALIDARG as u32);
    assert_eq!(call32(&mut w, "CoMarshalInterThreadInterfaceInStream", &[0, 0, 0]), E_INVALIDARG as u32);
}
