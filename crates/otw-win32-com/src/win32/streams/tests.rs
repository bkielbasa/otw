//! Windows.Storage.Streams' classes against what Windows gave
//! `streams2772.cpp` (run 52568113598, Server 2025 and 2022, x64 and x86
//! alike): the values here are its answers to the same calls, asked as a
//! 64-bit and as a 32-bit program, each method through its vtable.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{High, Sparse};

const WRITER: &str = "Windows.Storage.Streams.DataWriter";
const MEMORY: &str = "Windows.Storage.Streams.InMemoryRandomAccessStream";
const REFERENCE: &str = "Windows.Storage.Streams.RandomAccessStreamReference";

const IID: u32 = 0x5000;
const OUT: u32 = 0x5100;
const DATA: u32 = 0x5300;
const HANDLER: u32 = 0x8000;
const ADD_REF: u64 = 0x6000_0010;
const RELEASE: u64 = 0x6000_0020;
const INVOKE: u64 = 0x6000_0030;

/// The program's memory, its handler's calls noted.
struct Memory {
    bytes: Sparse,
    calls: Vec<(u64, Vec<u64>)>,
    xmm: [u64; 2],
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.bytes.ptr_size()
    }
    fn call_guest_at(&mut self, function: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((function, args.to_vec()));
        Some(0)
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm[index]
    }
}

struct Program {
    ctx: ApiContext,
    m: Memory,
}

fn context(x64: bool) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().needs_nt = true;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = Rc::new(procs);
    ctx
}

impl Program {
    fn new(ptr: u32) -> Program {
        let mut m = Memory { bytes: Sparse::new(ptr), calls: Vec::new(), xmm: [0; 2] };
        // The program's Completed handler.
        m.write_ptr(HANDLER, u64::from(HANDLER) + 0x100).unwrap();
        for (i, method) in [0x6000_0000, ADD_REF, RELEASE, INVOKE].into_iter().enumerate() {
            m.write_ptr(HANDLER + 0x100 + ptr * i as u32, method).unwrap();
        }
        Program { ctx: context(ptr == 8), m }
    }

    fn wide(&self) -> bool {
        self.m.ptr_size() == 8
    }

    /// What a call wrote at `OUT`: a pointer.
    fn out(&mut self) -> u64 {
        self.m.bytes.read_ptr(OUT).unwrap()
    }

    fn u32_out(&mut self) -> u32 {
        self.m.bytes.read_u32(OUT).unwrap()
    }

    fn u64_out(&mut self) -> u64 {
        self.m.read_u64_at(OUT.into()).unwrap()
    }

    /// The method `name` of the interface pointer `object`, as the vtable
    /// has it, with `args` after `this`; OUT filled first.
    fn call(&mut self, object: u64, name: &str, args: &[u64]) -> u64 {
        self.m.write_u64_at(OUT.into(), 0x7777_7777_7777_7777).unwrap();
        let entry = named_entry(&self.ctx, &mut self.m, object, name);
        let all: Vec<u64> = [object].iter().chain(args).copied().collect();
        let outcome = call(&self.ctx, &mut self.m, &entry, &all).unwrap();
        if !self.wide() {
            assert_eq!(outcome.arg_count, all.len(), "{entry}'s stack slots");
        }
        outcome.wide.unwrap()
    }

    /// A 64-bit value as the program passes it by value.
    fn long(&self, value: u64) -> Vec<u64> {
        if self.wide() { vec![value] } else { vec![value & 0xFFFF_FFFF, value >> 32] }
    }

    fn factory(&mut self, class: &str, iid: &str) -> (u64, u64) {
        self.m.write_bytes(IID, &guid_bytes(iid)).unwrap();
        self.m.write_ptr(OUT, 0x77).unwrap();
        let hr = activation_factory(&self.ctx, &mut self.m, class, IID, OUT).unwrap();
        (hr, self.out())
    }

    /// `object`'s interface `iid`: the pointer, or None.
    fn query(&mut self, object: u64, iid: &str) -> Option<u64> {
        self.m.write_bytes(IID, &guid_bytes(iid)).unwrap();
        let hr = self.call(object, "QueryInterface", &[IID.into(), OUT.into()]);
        let at = self.out();
        assert_eq!((hr == S_OK, hr == E_NOINTERFACE), (at != 0, at == 0));
        (at != 0).then_some(at)
    }

    fn activate(&mut self, class: &str) -> u64 {
        let (_, factory) = self.factory(class, iid(Factory));
        assert_eq!(self.call(factory, "ActivateInstance", &[OUT.into()]), S_OK);
        self.out()
    }

    /// GetRuntimeClassName: the HRESULT and the text.
    fn name(&mut self, object: u64) -> (u64, String) {
        let hr = self.call(object, "GetRuntimeClassName", &[OUT.into()]);
        let name = self.out();
        (hr, hstring_text(&mut self.m, name))
    }

    fn write(&mut self, writer: u64, bytes: &[u8]) {
        self.m.write_bytes(DATA, bytes).unwrap();
        assert_eq!(self.call(writer, "WriteBytes", &[bytes.len() as u64, DATA.into()]), S_OK);
    }

    fn unstored(&mut self, writer: u64) -> (u64, u32) {
        let hr = self.call(writer, "get_UnstoredBufferLength", &[OUT.into()]);
        (hr, self.u32_out())
    }

    /// An IBuffer's bytes, by IBufferByteAccess.
    fn bytes(&mut self, buffer: u64) -> Vec<u8> {
        assert_eq!(self.call(buffer, "get_Length", &[OUT.into()]), S_OK);
        let length = self.u32_out() as usize;
        let access = self.query(buffer, iid(ByteAccess)).unwrap();
        assert_eq!(self.call(access, "Buffer", &[OUT.into()]), S_OK);
        let data = self.out();
        self.m.read_bytes_at(data, length).unwrap()
    }

    fn detach(&mut self, writer: u64) -> Vec<u8> {
        assert_eq!(self.call(writer, "DetachBuffer", &[OUT.into()]), S_OK);
        let buffer = self.out();
        self.bytes(buffer)
    }

    fn buffer(&mut self, bytes: &[u8]) -> u64 {
        let writer = self.activate(WRITER);
        self.write(writer, bytes);
        assert_eq!(self.call(writer, "DetachBuffer", &[OUT.into()]), S_OK);
        self.out()
    }

    /// A stream's size and position, each with its HRESULT.
    fn place(&mut self, stream: u64) -> [(u64, u64); 2] {
        ["get_Size", "get_Position"].map(|name| {
            let hr = self.call(stream, name, &[OUT.into()]);
            (hr, self.u64_out())
        })
    }

    fn put(&mut self, stream: u64, bytes: &[u8]) {
        let buffer = self.buffer(bytes);
        let output = self.query(stream, iid(Output)).unwrap();
        assert_eq!(self.call(output, "WriteAsync", &[buffer, OUT.into()]), S_OK);
        let operation = self.out();
        assert_eq!(self.call(operation, "GetResults", &[OUT.into()]), S_OK);
        assert_eq!(self.u32_out() as usize, bytes.len());
    }

    fn read(&mut self, stream: u64, count: u32) -> Vec<u8> {
        let room = self.buffer(&[]);
        let input = self.query(stream, iid(Input)).unwrap();
        assert_eq!(self.call(input, "ReadAsync", &[room, count.into(), 0, OUT.into()]), S_OK);
        let operation = self.out();
        assert_eq!(self.call(operation, "GetResults", &[OUT.into()]), S_OK);
        assert_eq!(self.out(), room, "the buffer it was given");
        self.bytes(room)
    }
}

/// The entry point `object`'s vtable has for `name`.
fn named_entry(ctx: &ApiContext, m: &mut dyn GuestMemory, object: u64, name: &str) -> String {
    let face = ctx.shared.borrow().ext.get::<State>().faces[&(object as u32)].1;
    let slot = methods(face).position(|(method, _)| method == name).unwrap_or_else(|| panic!("{face:?} has no {name}"));
    let table = m.read_ptr(object as u32).unwrap() as u32;
    let entry = m.read_ptr(table + slot as u32 * m.ptr_size()).unwrap() as u32;
    let found = ctx.builtin.iter().find(|(_, &at)| at == entry).expect("a vtable entry").0.clone();
    assert_eq!(found, format!("{}{name}", prefix(face)));
    found
}

fn both(test: impl Fn(Program)) {
    test(Program::new(8));
    test(Program::new(4));
}

const SAME: [&str; 2] = [IUNKNOWN, IINSPECTABLE];

#[test]
fn the_classes_have_factories_with_their_statics() {
    both(|mut p| {
        for (class, statics) in [(WRITER, Some(WriterFactory)), (MEMORY, None), (REFERENCE, Some(ReferenceStatics))] {
            assert!(is_class(class));
            let (hr, factory) = p.factory(class, iid(Factory));
            assert_eq!((hr, p.factory(class, iid(Factory)).1), (S_OK, factory), "{class}: one factory");
            assert_eq!(p.name(factory), (E_ILLEGAL_METHOD_CALL, String::new()));
            for same in SAME {
                assert_eq!(p.query(factory, same), Some(factory));
            }
            assert_eq!(p.query(factory, IAGILEOBJECT).is_some(), class != MEMORY);
            for other in [WriterFactory, ReferenceStatics, Closable] {
                assert_eq!(p.query(factory, iid(other)).is_some(), Some(other) == statics, "{class} {other:?}");
            }
        }
        assert!(!is_class("Windows.Storage.Streams.DataReader"));
        let (_, factory) = p.factory(REFERENCE, iid(Factory));
        assert_eq!(p.call(factory, "ActivateInstance", &[OUT.into()]), CLASS_E_CLASSNOTAVAILABLE);
        assert_eq!(p.out(), 0);
        for (class, has) in [(WRITER, vec![Writer, Closable]), (MEMORY, vec![Random, Input, Output, Closable])] {
            let object = p.activate(class);
            assert_eq!(p.name(object), (S_OK, class.to_owned()));
            for face in FACES {
                assert_eq!(p.query(object, iid(face)).is_some(), has.contains(&face), "{class} {face:?}");
            }
            for same in [IUNKNOWN, IINSPECTABLE, IAGILEOBJECT] {
                assert_eq!(p.query(object, same), Some(object));
            }
        }
    });
}

/// The probe's writes, in its order: how many bytes there were then.
fn fill(p: &mut Program, writer: u64) -> (u64, u32, u32) {
    p.m.write_bytes(DATA, &[1, 2, 3, 4, 5]).unwrap();
    let guid = guid_bytes("01234567-89ab-cdef-0123-456789abcdef");
    p.m.write_bytes(DATA + 16, &guid).unwrap();
    let by_value: Vec<u64> = if p.wide() { vec![u64::from(DATA) + 16] } else { guid.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap()).into()).collect() };
    let mut writes: Vec<(&str, Vec<u64>)> = vec![
        ("WriteByte", vec![0xFE]),
        ("WriteBytes", vec![5, DATA.into()]),
        ("WriteBytes", vec![0, DATA.into()]),
        ("WriteBytes", vec![0, 0]),
        ("WriteBoolean", vec![1]),
        ("WriteInt16", vec![0x0102]),
        ("WriteUInt16", vec![0x0304]),
        ("WriteInt32", vec![0x0102_0304]),
        ("WriteUInt32", vec![0x0506_0708]),
        ("WriteInt64", p.long(0x0102_0304_0506_0708)),
        ("WriteUInt64", p.long(0x1112_1314_1516_1718)),
    ];
    // (A 64-bit program's floats are in XMM1.)
    writes.push(("WriteSingle", vec![1.5f32.to_bits().into()]));
    writes.push(("WriteDouble", p.long(1.5f64.to_bits())));
    writes.push(("WriteGuid", by_value));
    for (name, args) in writes {
        p.m.xmm[1] = if name == "WriteSingle" { 1.5f32.to_bits().into() } else { 1.5f64.to_bits() };
        assert_eq!(p.call(writer, name, &args), S_OK, "{name}");
    }
    let text = u64::from(new_hstring(&p.ctx, &mut p.m, "a\u{e9}\u{20ac}"));
    let hr = p.call(writer, "MeasureString", &[text, OUT.into()]);
    let measured = p.u32_out();
    assert_eq!(p.call(writer, "WriteString", &[text, OUT.into()]), hr);
    (hr, measured, p.u32_out())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn a_writer_puts_down_numbers_big_endian_and_text_in_its_encoding() {
    both(|mut p| {
        const NUMBERS: &str = "fe0102030405010102030401020304050607080102030405060708\
                               11121314151617183fc000003ff80000000000000123456789abcdefefcdab8967452301";
        let writer = p.activate(WRITER);
        for (name, value) in [("get_UnicodeEncoding", 0), ("get_ByteOrder", 1)] {
            assert_eq!((p.call(writer, name, &[OUT.into()]), p.u32_out()), (S_OK, value), "{name}");
        }
        assert_eq!(p.detach(writer), []);
        assert_eq!(fill(&mut p, writer), (S_OK, 6, 6), "UTF-8: bytes");
        assert_eq!(p.unstored(writer), (S_OK, 0x45));
        assert_eq!(hex(&p.detach(writer)), format!("{NUMBERS}61c3a9e282ac"));
        assert_eq!(p.unstored(writer), (S_OK, 0));
        // UTF-16BE: counted in characters.
        assert_eq!(p.call(writer, "put_UnicodeEncoding", &[2]), S_OK);
        assert_eq!(fill(&mut p, writer), (S_OK, 3, 3));
        assert_eq!(hex(&p.detach(writer)), format!("{NUMBERS}006100e920ac"));
        // An encoding there is not is refused when it is used, a byte
        // order there is not is big-endian.
        assert_eq!(p.call(writer, "put_UnicodeEncoding", &[3]), S_OK);
        assert_eq!(p.call(writer, "put_ByteOrder", &[2]), S_OK);
        assert_eq!(fill(&mut p, writer), (E_UNEXPECTED, 0, 0));
        assert_eq!(hex(&p.detach(writer)), NUMBERS);
        assert_eq!(p.call(writer, "put_ByteOrder", &[0]), S_OK);
        assert_eq!(p.call(writer, "WriteInt32", &[0x0102_0304]), S_OK);
        assert_eq!(p.detach(writer), [4, 3, 2, 1]);
    });
}

#[test]
fn a_detached_buffer_has_room_and_is_written_again() {
    both(|mut p| {
        let buffer = p.buffer(&[0xFE, 1, 2, 3, 4, 5]);
        assert_eq!(p.name(buffer), (S_OK, "Windows.Storage.Streams.IBuffer".into()));
        assert_eq!(p.call(buffer, "get_Capacity", &[OUT.into()]), S_OK);
        let capacity = p.u32_out();
        assert!(capacity > 6);
        assert_eq!(p.call(buffer, "put_Length", &[3]), S_OK);
        assert_eq!(p.call(buffer, "put_Length", &[u64::from(capacity) + 1]), E_INVALIDARG);
        assert_eq!(p.bytes(buffer), [0xFE, 1, 2]);
        let writer = p.activate(WRITER);
        // (A range goes by the room, not the length.)
        for (name, args) in [("WriteBuffer", vec![buffer]), ("WriteBuffer", vec![0]), ("WriteBufferRange", vec![buffer, 1, 2]), ("WriteBufferRange", vec![buffer, 2, 2]), ("WriteBufferRange", vec![buffer, 3, 0])] {
            assert_eq!(p.call(writer, name, &args), S_OK, "{name} {args:?}");
        }
        assert_eq!(p.detach(writer), [0xFE, 1, 2, 1, 2, 2, 3]);
    });
}

#[test]
fn a_writer_stores_into_its_stream_and_gives_it_back() {
    both(|mut p| {
        let stream = p.activate(MEMORY);
        let output = p.query(stream, iid(Output)).unwrap();
        let (_, make) = p.factory(WRITER, iid(WriterFactory));
        assert_eq!(p.call(make, "CreateDataWriter", &[0, OUT.into()]), S_OK);
        assert_ne!(p.out(), 0, "a writer of no stream");
        assert_eq!(p.call(make, "CreateDataWriter", &[output, OUT.into()]), S_OK);
        let writer = p.out();
        p.write(writer, &[1, 2, 3, 4, 5]);
        assert_eq!(p.unstored(writer), (S_OK, 5));
        assert_eq!(p.place(stream), [(S_OK, 0), (S_OK, 0)]);
        assert_eq!(p.call(writer, "StoreAsync", &[OUT.into()]), S_OK);
        let operation = p.out();
        assert_eq!(p.name(operation), (S_OK, "Windows.Foundation.IAsyncOperation`1<UInt32>".into()));
        assert_eq!(p.unstored(writer), (S_OK, 0));
        assert_eq!(p.place(stream), [(S_OK, 5), (S_OK, 5)]);
        // The handler: none, then called once with the operation and
        // Completed; a second one refused.
        assert_eq!((p.call(operation, "get_Completed", &[OUT.into()]), p.out()), (S_OK, 0));
        assert_eq!(p.call(operation, "put_Completed", &[HANDLER.into()]), S_OK);
        assert_eq!(p.m.calls, [(ADD_REF, vec![HANDLER.into()]), (INVOKE, vec![HANDLER.into(), operation, 1])]);
        assert_eq!(p.call(operation, "put_Completed", &[HANDLER.into()]), E_ILLEGAL_DELEGATE_ASSIGNMENT);
        let info = p.query(operation, iid(AsyncInfo)).unwrap();
        assert_eq!((p.call(info, "get_Status", &[OUT.into()]), p.u32_out()), (S_OK, 1));
        assert_eq!((p.call(info, "get_ErrorCode", &[OUT.into()]), p.u32_out()), (S_OK, 0));
        for _ in 0..2 {
            assert_eq!((p.call(operation, "GetResults", &[OUT.into()]), p.u32_out()), (S_OK, 5));
        }
        assert_eq!(p.call(info, "Close", &[]), S_OK);
        assert_eq!((p.call(operation, "GetResults", &[OUT.into()]), p.u32_out()), (E_ILLEGAL_METHOD_CALL, 0));
        // Let go, it lets go of the handler.
        p.m.calls.clear();
        p.call(info, "Release", &[]);
        assert_eq!(p.call(operation, "Release", &[]), 0);
        assert_eq!(p.m.calls, [(RELEASE, vec![HANDLER.into()])]);
        // A flush leaves what was not stored with the writer.
        p.write(writer, &[1, 2, 3]);
        assert_eq!(p.call(writer, "FlushAsync", &[OUT.into()]), S_OK);
        let flushed = p.out();
        assert_eq!(p.call(flushed, "GetResults", &[OUT.into()]), S_OK);
        assert_eq!(p.m.bytes.read_bytes(OUT, 1).unwrap(), [1]);
        assert_eq!(p.unstored(writer), (S_OK, 3));
        assert_eq!((p.call(writer, "DetachStream", &[OUT.into()]), p.out()), (S_OK, output));
        assert_eq!((p.call(writer, "DetachStream", &[OUT.into()]), p.out()), (S_OK, 0));
        assert_eq!((p.call(writer, "StoreAsync", &[OUT.into()]), p.out()), (NO_STREAM, 0));
        assert_eq!(p.unstored(writer), (S_OK, 3));
        // Without its stream the writer goes alone.
        assert_eq!(p.call(writer, "Release", &[]), 0);
        assert_eq!(p.place(stream), [(S_OK, 5), (S_OK, 5)]);
        // With it, the stream is closed.
        assert_eq!(p.call(make, "CreateDataWriter", &[output, OUT.into()]), S_OK);
        let writer = p.out();
        assert_eq!(p.call(writer, "Release", &[]), 0);
        assert_eq!(p.place(stream), [(RO_E_CLOSED, 0), (RO_E_CLOSED, 5)]);
    });
}

#[test]
fn a_closed_writer_answers_closed() {
    both(|mut p| {
        let writer = p.activate(WRITER);
        p.write(writer, &[1]);
        assert_eq!((p.call(writer, "StoreAsync", &[OUT.into()]), p.out()), (NO_STREAM, 0));
        assert_eq!(p.call(writer, "FlushAsync", &[OUT.into()]), NO_STREAM);
        assert_eq!((p.call(writer, "DetachStream", &[OUT.into()]), p.out()), (S_OK, 0));
        let closable = p.query(writer, iid(Closable)).unwrap();
        for _ in 0..2 {
            assert_eq!(p.call(closable, "Close", &[]), S_OK);
        }
        assert_eq!(p.call(writer, "WriteByte", &[1]), RO_E_CLOSED);
        assert_eq!(p.unstored(writer), (RO_E_CLOSED, 0));
        for name in ["DetachBuffer", "StoreAsync", "DetachStream"] {
            assert_eq!((p.call(writer, name, &[OUT.into()]), p.out()), (RO_E_CLOSED, 0), "{name}");
        }
    });
}

#[test]
fn a_stream_keeps_its_bytes_and_shares_them_with_its_parts() {
    both(|mut p| {
        let stream = p.activate(MEMORY);
        p.put(stream, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(p.place(stream), [(S_OK, 8), (S_OK, 8)]);
        assert_eq!(p.read(stream, 4), []);
        let seek = |p: &mut Program, to: u64| {
            let args = p.long(to);
            assert_eq!(p.call(stream, "Seek", &args), S_OK);
        };
        seek(&mut p, 2);
        assert_eq!(p.read(stream, 4), [3, 4, 5, 6]);
        assert_eq!(p.place(stream), [(S_OK, 8), (S_OK, 6)]);
        // Past the end: nothing to read, zeros between once written.
        seek(&mut p, 20);
        assert_eq!(p.place(stream), [(S_OK, 8), (S_OK, 20)]);
        assert_eq!(p.read(stream, 4), []);
        p.put(stream, &[1, 2]);
        assert_eq!(p.place(stream), [(S_OK, 22), (S_OK, 22)]);
        seek(&mut p, 6);
        assert_eq!(p.read(stream, 20), [7, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2]);
        for size in [4, 6] {
            let args = p.long(size);
            assert_eq!(p.call(stream, "put_Size", &args), S_OK);
            assert_eq!(p.place(stream), [(S_OK, size), (S_OK, 22)]);
        }
        let at = |p: &mut Program, name: &str, from: u64| {
            let args = [p.long(from), vec![OUT.into()]].concat();
            assert_eq!(p.call(stream, name, &args), S_OK);
            p.out()
        };
        let input = at(&mut p, "GetInputStreamAt", 1);
        assert_eq!(p.name(input).1, "Windows.Storage.Streams.InputStreamOverStream");
        assert_eq!(p.read(input, 8), [2, 3, 4, 0, 0]);
        let output = at(&mut p, "GetOutputStreamAt", 2);
        assert_eq!(p.name(output).1, "Windows.Storage.Streams.OutputStreamOverStream");
        assert!(p.query(output, iid(Input)).is_none());
        p.put(output, &[6]);
        assert_eq!(p.place(stream), [(S_OK, 6), (S_OK, 22)]);
        assert_eq!(p.call(stream, "CloneStream", &[OUT.into()]), S_OK);
        let clone = p.out();
        assert_eq!(p.name(clone).1, "Windows.Storage.Streams.RandomAccessStreamOverStream");
        assert_eq!(p.place(clone), [(S_OK, 6), (S_OK, 0)]);
        assert_eq!(p.read(clone, 8), [1, 2, 6, 4, 0, 0]);
        let args = p.long(3);
        assert_eq!(p.call(clone, "put_Size", &args), S_OK);
        assert_eq!(p.place(stream), [(S_OK, 3), (S_OK, 22)]);
        // Closed, it answers so; its clone goes on.
        let closable = p.query(stream, iid(Closable)).unwrap();
        assert_eq!(p.call(closable, "Close", &[]), S_OK);
        assert_eq!(p.place(stream), [(RO_E_CLOSED, 0), (RO_E_CLOSED, 22)]);
        let args = p.long(0);
        assert_eq!(p.call(stream, "Seek", &args), RO_E_CLOSED);
        let buffer = p.buffer(&[1, 2]);
        let (own_out, own_in) = (p.query(stream, iid(Output)).unwrap(), p.query(stream, iid(Input)).unwrap());
        assert_eq!((p.call(own_out, "WriteAsync", &[buffer, OUT.into()]), p.out()), (RO_E_CLOSED, 0));
        assert_eq!((p.call(own_in, "ReadAsync", &[buffer, 2, 0, OUT.into()]), p.out()), (RO_E_CLOSED, 0));
        assert_eq!(p.place(clone), [(S_OK, 3), (S_OK, 6)]);
    });
}

#[test]
fn reading_more_than_the_buffer_holds_is_an_operation_that_failed() {
    both(|mut p| {
        let stream = p.activate(MEMORY);
        let (input, output) = (p.query(stream, iid(Input)).unwrap(), p.query(stream, iid(Output)).unwrap());
        assert_eq!((p.call(output, "WriteAsync", &[0, OUT.into()]), p.out()), (E_POINTER, 0));
        let buffer = p.buffer(&[1]);
        assert_eq!(p.call(input, "ReadAsync", &[buffer, 0x1_0000, 0, OUT.into()]), S_OK);
        let operation = p.out();
        assert_eq!(p.call(operation, "put_Completed", &[HANDLER.into()]), S_OK);
        assert_eq!(p.m.calls.last(), Some(&(INVOKE, vec![HANDLER.into(), operation, 3])));
        let info = p.query(operation, iid(AsyncInfo)).unwrap();
        assert_eq!((p.call(info, "get_ErrorCode", &[OUT.into()]), p.u32_out()), (S_OK, E_INVALIDARG as u32));
        assert_eq!((p.call(operation, "GetResults", &[OUT.into()]), p.out()), (E_INVALIDARG, 0));
    });
}

#[test]
fn a_reference_opens_its_stream_from_the_start_each_time() {
    both(|mut p| {
        let (_, make) = p.factory(REFERENCE, iid(ReferenceStatics));
        for name in ["CreateFromStream", "CreateFromUri", "CreateFromFile"] {
            assert_eq!((p.call(make, name, &[0, OUT.into()]), p.out()), (E_POINTER, 0), "{name}");
        }
        let stream = p.activate(MEMORY);
        p.put(stream, &[1, 2, 3, 4, 5]);
        assert_eq!(p.call(make, "CreateFromStream", &[stream, OUT.into()]), S_OK);
        let reference = p.out();
        assert_eq!(p.name(reference), (S_OK, REFERENCE.into()));
        for _ in 0..2 {
            assert_eq!(p.call(reference, "OpenReadAsync", &[OUT.into()]), S_OK);
            let operation = p.out();
            assert_eq!((p.call(operation, "GetTrustLevel", &[OUT.into()]), p.u32_out()), (S_OK, 1));
            assert_eq!(p.call(operation, "GetResults", &[OUT.into()]), S_OK);
            let opened = p.out();
            assert_eq!(p.name(opened).1, "Windows.Storage.Streams.IRandomAccessStream");
            let typed = p.query(opened, iid(ContentType)).unwrap();
            assert_eq!((p.call(typed, "get_ContentType", &[OUT.into()]), p.out()), (S_OK, 0));
            let random = p.query(opened, iid(Random)).unwrap();
            assert_eq!(p.place(random), [(S_OK, 5), (S_OK, 0)]);
            assert_eq!(p.read(opened, 3), [1, 2, 3]);
            assert_eq!(p.place(stream), [(S_OK, 5), (S_OK, 5)]);
        }
    });
}

#[test]
fn what_is_let_go_leaves_nothing_behind() {
    both(|mut p| {
        // The factories and the vtables stay: made first.
        let writer = p.activate(WRITER);
        let stream = p.activate(MEMORY);
        let objects = |p: &Program| p.ctx.shared.borrow().ext.get::<State>().objects.len();
        let before = objects(&p);
        let buffer = p.buffer(&[1, 2, 3]);
        assert_eq!(objects(&p), before + 2, "a writer and its buffer");
        let output = p.query(stream, iid(Output)).unwrap();
        assert_eq!(p.call(output, "WriteAsync", &[buffer, OUT.into()]), S_OK);
        let operation = p.out();
        assert_eq!(p.call(operation, "Release", &[]), 0);
        assert_eq!(p.call(buffer, "Release", &[]), 0);
        assert_eq!(objects(&p), before + 1);
        assert_eq!(p.call(writer, "Release", &[]), 0);
        assert_eq!(objects(&p), before);
        // The pointer is no object's any more.
        let gone = call(&p.ctx, &mut p.m, "RS_Buffer_Release", &[buffer]).unwrap();
        assert_eq!(gone.wide, Some(E_INVALIDARG));
    });
}

/// A 64-bit program's strings, bytes and outs may be above 4 GiB, an out
/// at a multiple of 4 GiB among them (#2028).
#[test]
fn a_64_bit_programs_addresses_are_used_whole() {
    const HEAP: u64 = 0x8_0000_0000;
    let (ctx, mut m) = (context(true), High::new());
    m.write_bytes(IID, &guid_bytes(iid(Factory))).unwrap();
    assert_eq!(activation_factory(&ctx, &mut m, WRITER, IID, OUT), Some(S_OK));
    let factory = m.read_ptr(OUT).unwrap();
    let ask = |m: &mut High, object: u64, name: &str, args: &[u64]| {
        let entry = named_entry(&ctx, m, object, name);
        let all: Vec<u64> = [object].iter().chain(args).copied().collect();
        call(&ctx, m, &entry, &all).unwrap().wide.unwrap()
    };
    assert_eq!(ask(&mut m, factory, "ActivateInstance", &[HEAP]), S_OK);
    let writer = m.read_ptr_at(HEAP).unwrap();
    m.write_bytes_at(HEAP + 0x100, &[7, 8, 9]).unwrap();
    assert_eq!(ask(&mut m, writer, "WriteBytes", &[3, HEAP + 0x100]), S_OK);
    assert_eq!(ask(&mut m, writer, "get_UnstoredBufferLength", &[HEAP]), S_OK);
    assert_eq!(m.read_u32_at(HEAP), Some(3));
    assert_eq!(ask(&mut m, writer, "DetachBuffer", &[HEAP]), S_OK);
    let buffer = m.read_ptr_at(HEAP).unwrap();
    m.write_bytes_at(HEAP + 0x200, &guid_bytes(iid(ByteAccess))).unwrap();
    assert_eq!(ask(&mut m, buffer, "QueryInterface", &[HEAP + 0x200, HEAP]), S_OK);
    let access = m.read_ptr_at(HEAP).unwrap();
    assert_eq!(ask(&mut m, access, "Buffer", &[HEAP]), S_OK);
    let data = m.read_ptr_at(HEAP).unwrap();
    assert_eq!(m.read_bytes_at(data, 3).unwrap(), [7, 8, 9]);
}
