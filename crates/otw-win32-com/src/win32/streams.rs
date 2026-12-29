//! `Windows.Storage.Streams`: `DataWriter`, `InMemoryRandomAccessStream`
//! and `RandomAccessStreamReference` (#2772). Telegram Desktop makes a
//! DataWriter as it starts, for the pictures it gives the system's media
//! controls; with the class unregistered its C++/WinRT code throws through
//! all its frames and the program ends. It takes the two other classes to
//! hand such a picture over.
//!
//! ```text
//! stream = InMemoryRandomAccessStream(); writer = DataWriter(stream)
//! writer.WriteBytes(picture); writer.StoreAsync(); writer.DetachStream()
//! picture = RandomAccessStreamReference.CreateFromStream(stream)
//! ```
//!
//! What each gives is as measured (`scripts/windows-oracle/streams2772.cpp`,
//! Server 2025 and 2022, x64 and x86, either apartment, all the same; the
//! methods' order from the SDK's headers):
//!
//! - a writer keeps what is written until `StoreAsync` puts it in its
//!   stream; without one that is ERROR_INVALID_OPERATION's
//!   HRESULT (`NO_STREAM`), and `DetachBuffer` gives it as an IBuffer;
//! - numbers are big-endian unless the program says otherwise, strings
//!   UTF-8 (counted in bytes) or UTF-16 (counted in characters);
//! - a writer closed, or let go with its stream, closes the stream; a
//!   closed object answers RO_E_CLOSED;
//! - a stream written past its end has zeros between; its clones, parts
//!   and what a reference opens share its bytes, each with a position of
//!   its own.
//!
//! A stream here is only memory, so an operation has ended when it is
//! handed out: its Completed handler is called as it is set, on the
//! thread that sets it, as Windows' operations that have ended do.
//!
//! The objects are counted, and what they hold is let go with them. Not
//! here: IMarshal, IWeakReferenceSource and GetIids' lists; a stream, a
//! buffer, a file or a URI that is not one of these objects (E_NOTIMPL);
//! the classes `Buffer` and `DataReader`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::win32::nt::{hstring_text, new_hstring};
use crate::win32::winrt::guid_bytes;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const E_ILLEGAL_METHOD_CALL: u64 = 0x8000_000E;
const RO_E_CLOSED: u64 = 0x8000_0013;
const E_ILLEGAL_DELEGATE_ASSIGNMENT: u64 = 0x8000_0018;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_UNEXPECTED: u64 = 0x8000_FFFF;
const CLASS_E_CLASSNOTAVAILABLE: u64 = 0x8004_0111;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
const E_INVALIDARG: u64 = 0x8007_0057;
/// What a writer without a stream answers a store or a flush.
const NO_STREAM: u64 = 0x8007_10DD;

/// The most one stream or writer holds: a program's larger size is
/// refused rather than taken from the system.
const MOST: u64 = 1 << 28;

/// The interfaces, each with a vtable of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Face {
    Factory,
    WriterFactory,
    ReferenceStatics,
    Writer,
    Closable,
    Buffer,
    ByteAccess,
    Random,
    Input,
    Output,
    ContentType,
    /// IRandomAccessStreamWithContentType, which has no methods.
    Typed,
    Reference,
    AsyncInfo,
    AsyncU32,
    AsyncBool,
    AsyncOpen,
    AsyncWrite,
    AsyncRead,
}

use Face::*;

const FACES: [Face; 19] = [
    Factory, WriterFactory, ReferenceStatics, Writer, Closable, Buffer, ByteAccess, Random, Input, Output, ContentType, Typed, Reference,
    AsyncInfo, AsyncU32, AsyncBool, AsyncOpen, AsyncWrite, AsyncRead,
];

const UNKNOWN: &[(&str, usize)] = &[("QueryInterface", 3), ("AddRef", 1), ("Release", 1)];
const INSPECTABLE: &[(&str, usize)] = &[("GetIids", 3), ("GetRuntimeClassName", 2), ("GetTrustLevel", 2)];
const OPERATION: &[(&str, usize)] = &[("put_Completed", 2), ("get_Completed", 2), ("GetResults", 2)];
const PROGRESS: &[(&str, usize)] = &[("put_Progress", 2), ("get_Progress", 2), ("put_Completed", 2), ("get_Completed", 2), ("GetResults", 2)];

/// An interface's own methods, each with the stack slots a 32-bit caller
/// passes it.
fn own_methods(face: Face) -> &'static [(&'static str, usize)] {
    match face {
        Factory => &[("ActivateInstance", 2)],
        WriterFactory => &[("CreateDataWriter", 3)],
        ReferenceStatics => &[("CreateFromFile", 3), ("CreateFromUri", 3), ("CreateFromStream", 3)],
        Writer => &[
            ("get_UnstoredBufferLength", 2),
            ("get_UnicodeEncoding", 2),
            ("put_UnicodeEncoding", 2),
            ("get_ByteOrder", 2),
            ("put_ByteOrder", 2),
            ("WriteByte", 2),
            ("WriteBytes", 3),
            ("WriteBuffer", 2),
            ("WriteBufferRange", 4),
            ("WriteBoolean", 2),
            ("WriteGuid", 5),
            ("WriteInt16", 2),
            ("WriteInt32", 2),
            ("WriteInt64", 3),
            ("WriteUInt16", 2),
            ("WriteUInt32", 2),
            ("WriteUInt64", 3),
            ("WriteSingle", 2),
            ("WriteDouble", 3),
            ("WriteDateTime", 3),
            ("WriteTimeSpan", 3),
            ("WriteString", 3),
            ("MeasureString", 3),
            ("StoreAsync", 2),
            ("FlushAsync", 2),
            ("DetachBuffer", 2),
            ("DetachStream", 2),
        ],
        Closable => &[("Close", 1)],
        Buffer => &[("get_Capacity", 2), ("get_Length", 2), ("put_Length", 2)],
        ByteAccess => &[("Buffer", 2)],
        Random => &[
            ("get_Size", 2),
            ("put_Size", 3),
            ("GetInputStreamAt", 4),
            ("GetOutputStreamAt", 4),
            ("get_Position", 2),
            ("Seek", 3),
            ("CloneStream", 2),
            ("get_CanRead", 2),
            ("get_CanWrite", 2),
        ],
        Input => &[("ReadAsync", 5)],
        Output => &[("WriteAsync", 3), ("FlushAsync", 2)],
        ContentType => &[("get_ContentType", 2)],
        Typed => &[],
        Reference => &[("OpenReadAsync", 2)],
        AsyncInfo => &[("get_Id", 2), ("get_Status", 2), ("get_ErrorCode", 2), ("Cancel", 1), ("Close", 1)],
        AsyncU32 | AsyncBool | AsyncOpen => OPERATION,
        AsyncWrite | AsyncRead => PROGRESS,
    }
}

/// The methods in the vtable's order.
fn methods(face: Face) -> impl Iterator<Item = (&'static str, usize)> {
    let inspectable = if face == ByteAccess { &[] } else { INSPECTABLE };
    UNKNOWN.iter().chain(inspectable).chain(own_methods(face)).copied()
}

fn iid(face: Face) -> &'static str {
    match face {
        Factory => "00000035-0000-0000-c000-000000000046",
        WriterFactory => "338c67c2-8b84-4c2b-9c50-7b8767847a1f",
        ReferenceStatics => "857309dc-3fbf-4e7d-986f-ef3b1a07a964",
        Writer => "64b89265-d341-4922-b38a-dd4af8808c4e",
        Closable => "30d5a829-7fa4-4026-83bb-d75bae4ea99e",
        Buffer => "905a0fe0-bc53-11df-8c49-001e4fc686da",
        ByteAccess => "905a0fef-bc53-11df-8c49-001e4fc686da",
        Random => "905a0fe1-bc53-11df-8c49-001e4fc686da",
        Input => "905a0fe2-bc53-11df-8c49-001e4fc686da",
        Output => "905a0fe6-bc53-11df-8c49-001e4fc686da",
        ContentType => "97d098a5-3b99-4de9-88a5-e11d2f50c795",
        Typed => "cc254827-4b3d-438f-9232-10c76bc7e038",
        Reference => "33ee3134-1dd6-4e3a-8067-d1c162e8642b",
        AsyncInfo => "00000036-0000-0000-c000-000000000046",
        AsyncU32 => "ef60385f-be78-584b-aaef-7829ada2b0de",
        AsyncBool => "cdb5efb3-5788-509d-9be1-71ccb8a3362a",
        AsyncOpen => "c4a57c5e-32b0-55b3-ad13-ce1c23041ed6",
        AsyncWrite => "eccb574a-c684-5572-a679-6b0842cfb57f",
        AsyncRead => "d26b2819-897f-5c7d-84d6-56d796561431",
    }
}

const IUNKNOWN: &str = "00000000-0000-0000-c000-000000000046";
const IINSPECTABLE: &str = "af86e2e0-b12d-4c6a-9c5a-d7aa65101e90";
const IAGILEOBJECT: &str = "94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90";

/// The classes with a factory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Class {
    Writer,
    Memory,
    Reference,
}

const CLASSES: [(&str, Class); 3] = [
    ("Windows.Storage.Streams.DataWriter", Class::Writer),
    ("Windows.Storage.Streams.InMemoryRandomAccessStream", Class::Memory),
    ("Windows.Storage.Streams.RandomAccessStreamReference", Class::Reference),
];

fn class_of(name: &str) -> Option<Class> {
    CLASSES.iter().find(|(class, _)| *class == name).map(|&(_, class)| class)
}

pub fn is_class(name: &str) -> bool {
    class_of(name).is_some()
}

/// What a stream is: all of it, or a part from an offset on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Whole,
    Clone,
    Opened,
    Input,
    Output,
}

/// What an operation ends with.
#[derive(Clone, Copy, Debug)]
enum Outcome {
    U32(u32),
    Bool(bool),
    /// An interface pointer the operation holds.
    Object(u64),
    Failed(u64),
}

#[derive(Debug)]
enum What {
    Factory(Class),
    Writer { bytes: Vec<u8>, stream: u64, little_endian: bool, order: u32, encoding: u32 },
    /// The bytes are `capacity` of the program's heap at `data`.
    Buffer { data: u32, capacity: u32, length: u32 },
    Stream { part: Part, bytes: Rc<RefCell<Vec<u8>>>, position: u64 },
    Reference { stream: u64 },
    Operation { face: Face, outcome: Outcome, handler: u64, progress: u64 },
}

#[derive(Debug)]
struct Object {
    what: What,
    references: u32,
    closed: bool,
    faces: Vec<(Face, u32)>,
}

impl Object {
    /// The interfaces QueryInterface gives, the object's own first.
    fn interfaces(&self) -> &'static [Face] {
        match &self.what {
            What::Factory(Class::Writer) => &[Factory, WriterFactory],
            What::Factory(Class::Memory) => &[Factory],
            What::Factory(Class::Reference) => &[Factory, ReferenceStatics],
            What::Writer { .. } => &[Writer, Closable],
            What::Buffer { .. } => &[Buffer, ByteAccess],
            What::Stream { part, .. } => match part {
                Part::Whole | Part::Clone => &[Random, Input, Output, Closable],
                Part::Opened => &[Typed, Random, Input, Output, Closable, ContentType],
                Part::Input => &[Input, Closable],
                Part::Output => &[Output, Closable],
            },
            What::Reference { .. } => &[Reference],
            What::Operation { face, .. } => match face {
                AsyncBool => &[AsyncBool, AsyncInfo],
                AsyncOpen => &[AsyncOpen, AsyncInfo],
                AsyncWrite => &[AsyncWrite, AsyncInfo],
                AsyncRead => &[AsyncRead, AsyncInfo],
                _ => &[AsyncU32, AsyncInfo],
            },
        }
    }

    /// GetRuntimeClassName's name (None: a factory has none).
    fn name(&self) -> Option<&'static str> {
        Some(match &self.what {
            What::Factory(_) => return None,
            What::Writer { .. } => "Windows.Storage.Streams.DataWriter",
            What::Buffer { .. } => "Windows.Storage.Streams.IBuffer",
            What::Stream { part, .. } => match part {
                Part::Whole => "Windows.Storage.Streams.InMemoryRandomAccessStream",
                Part::Clone => "Windows.Storage.Streams.RandomAccessStreamOverStream",
                Part::Opened => "Windows.Storage.Streams.IRandomAccessStream",
                Part::Input => "Windows.Storage.Streams.InputStreamOverStream",
                Part::Output => "Windows.Storage.Streams.OutputStreamOverStream",
            },
            What::Reference { .. } => "Windows.Storage.Streams.RandomAccessStreamReference",
            What::Operation { face, .. } => match face {
                AsyncBool => "Windows.Foundation.IAsyncOperation`1<Boolean>",
                AsyncOpen => "Windows.Foundation.IAsyncOperation`1<Windows.Storage.Streams.IRandomAccessStreamWithContentType>",
                AsyncWrite => "Windows.Foundation.IAsyncOperationWithProgress`2<UInt32, UInt32>",
                AsyncRead => "Windows.Foundation.IAsyncOperationWithProgress`2<Windows.Storage.Streams.IBuffer, UInt32>",
                _ => "Windows.Foundation.IAsyncOperation`1<UInt32>",
            },
        })
    }
}

#[derive(Default, Debug)]
pub struct State {
    vtables: HashMap<Face, u32>,
    objects: HashMap<u32, Object>,
    /// Each interface pointer handed out: its object and interface.
    faces: HashMap<u32, (u32, Face)>,
    factories: HashMap<Class, u32>,
    last: u32,
}

fn prefix(face: Face) -> String {
    format!("RS_{face:?}_")
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    FACES.iter().flat_map(|&face| methods(face).map(move |(method, _)| format!("{}{method}", prefix(face)))).collect()
}

/// The interface and method an entry point names, and its stack slots.
fn named(name: &str) -> Option<(Face, &'static str, usize)> {
    let (face, method) = name.strip_prefix("RS_")?.split_once('_')?;
    let face = FACES.into_iter().find(|f| format!("{f:?}") == face)?;
    let (method, slots) = methods(face).find(|(m, _)| *m == method)?;
    Some((face, method, slots))
}

pub fn arg_count(name: &str) -> Option<usize> {
    named(name).map(|_| 5)
}

pub fn arg_count32(name: &str) -> Option<usize> {
    named(name).map(|(_, _, slots)| slots)
}

/// What `ask` finds in the object `id`.
fn with<T>(ctx: &ApiContext, id: u32, ask: impl FnOnce(&mut Object) -> T) -> Option<T> {
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&id).map(ask)
}

/// The object an interface pointer is of (None: not one of these).
fn object_at(ctx: &ApiContext, pointer: u64) -> Option<u32> {
    let pointer = u32::try_from(pointer).ok()?;
    ctx.shared.borrow().ext.get::<State>().faces.get(&pointer).map(|&(id, _)| id)
}

/// A new object, held once by whom it is given to.
fn new_object(ctx: &ApiContext, what: What) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.last += 1;
    let id = state.last;
    state.objects.insert(id, Object { what, references: 1, closed: false, faces: Vec::new() });
    id
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: Face) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&face) {
        return table;
    }
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * methods(face).count() as u32).unwrap_or(0);
    for (slot, (method, _)) in methods(face).enumerate() {
        let _ = memory.write_ptr(table + size * slot as u32, u64::from(ctx.builtin_proc(&format!("{}{method}", prefix(face)))));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(face, table);
    table
}

/// The pointer to `face` of the object `id` (no reference taken).
fn pointer(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, face: Face) -> u64 {
    let made = with(ctx, id, |o| o.faces.iter().find(|(f, _)| *f == face).map(|&(_, at)| at)).flatten();
    if let Some(at) = made {
        return u64::from(at);
    }
    let table = vtable(ctx, memory, face);
    let size = memory.ptr_size();
    let at = ctx.shared.borrow_mut().heap.alloc(2 * size).unwrap_or(0);
    let _ = memory.write_ptr(at, u64::from(table));
    with(ctx, id, |o| o.faces.push((face, at)));
    ctx.shared.borrow_mut().ext.get_mut::<State>().faces.insert(at, (id, face));
    u64::from(at)
}

/// The interface `wanted` names of the object `id`.
fn query(ctx: &ApiContext, id: u32, wanted: &[u8]) -> Option<Face> {
    with(ctx, id, |o| {
        let all = o.interfaces();
        let agile = !matches!(o.what, What::Factory(Class::Memory));
        if [IUNKNOWN, IINSPECTABLE].iter().any(|g| wanted == guid_bytes(g)) || agile && wanted == guid_bytes(IAGILEOBJECT) {
            return Some(all[0]);
        }
        all.iter().copied().find(|&face| wanted == guid_bytes(iid(face)))
    })
    .flatten()
}

/// Method `slot` of a program's object, called with `this` alone.
fn call_program(memory: &mut dyn GuestMemory, object: u64, slot: u64, args: &[u64]) {
    let size = u64::from(memory.ptr_size());
    let method = memory.read_ptr_at(object).filter(|&table| table != 0).and_then(|table| memory.read_ptr_at(table + slot * size)).unwrap_or(0);
    if method != 0 {
        let all: Vec<u64> = [object].iter().chain(args).copied().collect();
        let _ = memory.call_guest_at(method, &all);
    }
}

/// AddRef of an object, one of these or the program's (0: none).
fn hold(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    match object_at(ctx, object) {
        Some(id) => {
            with(ctx, id, |o| o.references += 1);
        }
        None if object != 0 => call_program(memory, object, 1, &[]),
        None => {}
    }
}

/// Release of one.
fn let_go(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    match object_at(ctx, object) {
        Some(id) => {
            release(ctx, memory, id);
        }
        None if object != 0 => call_program(memory, object, 2, &[]),
        None => {}
    }
}

/// One reference less; with the last, the object and what it holds go.
fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) -> u32 {
    let left = with(ctx, id, |o| {
        o.references = o.references.saturating_sub(1);
        o.references
    });
    if left != Some(0) {
        return left.unwrap_or(0);
    }
    close(ctx, memory, id);
    let gone = {
        let mut shared = ctx.shared.borrow_mut();
        let gone = shared.ext.get_mut::<State>().objects.remove(&id);
        for &(_, at) in gone.iter().flat_map(|o| &o.faces) {
            shared.ext.get_mut::<State>().faces.remove(&at);
            shared.heap.free(at);
        }
        gone
    };
    match gone.map(|o| o.what) {
        Some(What::Buffer { data, .. }) => {
            ctx.shared.borrow_mut().heap.free(data);
        }
        Some(What::Reference { stream }) => let_go(ctx, memory, stream),
        Some(What::Operation { outcome, handler, progress, .. }) => {
            for held in [if let Outcome::Object(at) = outcome { at } else { 0 }, handler, progress] {
                let_go(ctx, memory, held);
            }
        }
        _ => {}
    }
    0
}

/// IClosable::Close: a writer closes the stream it still has.
fn close(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32) {
    let stream = with(ctx, id, |o| {
        o.closed = true;
        match &mut o.what {
            What::Writer { stream, bytes, .. } => {
                bytes.clear();
                std::mem::take(stream)
            }
            _ => 0,
        }
    });
    let Some(stream) = stream.filter(|&stream| stream != 0) else { return };
    if let Some(own) = object_at(ctx, stream) {
        with(ctx, own, |o| o.closed = true);
    }
    let_go(ctx, memory, stream);
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        let _ = memory.write_ptr_at(at, value);
    }
}

fn put_u32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = memory.write_u32_at(at, value);
    }
}

/// The new object's `face` at `out`.
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, face: Face, what: What) -> u64 {
    let id = new_object(ctx, what);
    let at = pointer(ctx, memory, id, face);
    put_ptr(memory, out, at);
    S_OK
}

/// The operation that ended with `outcome` at `out`.
fn give_operation(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, face: Face, outcome: Outcome) -> u64 {
    give(ctx, memory, out, face, What::Operation { face, outcome, handler: 0, progress: 0 })
}

fn writer(stream: u64) -> What {
    What::Writer { bytes: Vec::new(), stream, little_endian: false, order: 1, encoding: 0 }
}

/// RoGetActivationFactory(class, iid, &factory).
pub fn activation_factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u32, out: u32) -> Option<u64> {
    let class = class_of(class)?;
    // (The IID and out are staged below 4 GiB, `registry::activation_factory`.)
    let wanted = memory.read_bytes(iid, 16).unwrap_or_default();
    let made = ctx.shared.borrow().ext.get::<State>().factories.get(&class).copied();
    let id = made.unwrap_or_else(|| {
        // (The reference it is made with is never let go: one a class.)
        let id = new_object(ctx, What::Factory(class));
        ctx.shared.borrow_mut().ext.get_mut::<State>().factories.insert(class, id);
        id
    });
    Some(query_interface(ctx, memory, id, &wanted, u64::from(out)))
}

fn query_interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, wanted: &[u8], out: u64) -> u64 {
    let Some(face) = query(ctx, id, wanted) else {
        put_ptr(memory, out, 0);
        return E_NOINTERFACE;
    };
    let at = pointer(ctx, memory, id, face);
    with(ctx, id, |o| o.references += 1);
    put_ptr(memory, out, at);
    S_OK
}

/// A 64-bit value given by value: one register, or two stack slots.
fn wide_arg(memory: &dyn GuestMemory, a: &[u64], index: usize) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if memory.ptr_size() == 8 {
        arg(index)
    } else {
        arg(index) & 0xFFFF_FFFF | arg(index + 1) << 32
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let (face, method, slots) = named(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let answer = |value: u64| Some(ApiOutcome::wide(value, slots));
    let Some(id) = object_at(ctx, arg(0)) else {
        return answer(E_INVALIDARG);
    };
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[streams] {face:?}.{method}");
    }
    let value = match method {
        "QueryInterface" => {
            let wanted = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
            query_interface(ctx, memory, id, &wanted, arg(2))
        }
        "AddRef" => with(ctx, id, |o| {
            o.references += 1;
            u64::from(o.references)
        })
        .unwrap_or(0),
        "Release" => u64::from(release(ctx, memory, id)),
        "GetIids" => {
            put_u32(memory, arg(1), 0);
            put_ptr(memory, arg(2), 0);
            S_OK
        }
        "GetRuntimeClassName" => match with(ctx, id, |o| o.name()).flatten() {
            Some(name) => {
                let name = new_hstring(ctx, memory, name);
                put_ptr(memory, arg(1), u64::from(name));
                S_OK
            }
            None => {
                put_ptr(memory, arg(1), 0);
                E_ILLEGAL_METHOD_CALL
            }
        },
        "GetTrustLevel" => {
            let partial = with(ctx, id, |o| matches!(o.what, What::Operation { face: AsyncOpen, .. }));
            put_u32(memory, arg(1), u32::from(partial == Some(true)));
            S_OK
        }
        _ => match face {
            Closable => {
                close(ctx, memory, id);
                S_OK
            }
            Factory | WriterFactory | ReferenceStatics => factory_call(ctx, memory, id, method, a),
            Writer => writer_call(ctx, memory, id, method, a),
            Buffer | ByteAccess => buffer_call(ctx, memory, id, method, arg(1)),
            Random | Input | Output | ContentType | Typed => stream_call(ctx, memory, id, method, a),
            Reference => open_read(ctx, memory, id, arg(1)),
            _ => operation_call(ctx, memory, id, arg(0), method, arg(1)),
        },
    };
    answer(value)
}

fn factory_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    match method {
        "ActivateInstance" => {
            let class = with(ctx, id, |o| if let What::Factory(class) = o.what { Some(class) } else { None }).flatten();
            match class {
                Some(Class::Writer) => give(ctx, memory, arg(1), Writer, writer(0)),
                Some(Class::Memory) => give(ctx, memory, arg(1), Random, What::Stream { part: Part::Whole, bytes: Rc::default(), position: 0 }),
                _ => {
                    put_ptr(memory, arg(1), 0);
                    CLASS_E_CLASSNOTAVAILABLE
                }
            }
        }
        // A writer of no stream is one all the same.
        "CreateDataWriter" => {
            hold(ctx, memory, arg(1));
            give(ctx, memory, arg(2), Writer, writer(arg(1)))
        }
        "CreateFromStream" if arg(1) != 0 => {
            hold(ctx, memory, arg(1));
            give(ctx, memory, arg(2), Reference, What::Reference { stream: arg(1) })
        }
        _ => {
            put_ptr(memory, arg(2), 0);
            if arg(1) == 0 { E_POINTER } else { E_NOTIMPL }
        }
    }
}

/// The text as `encoding` has it and how long the writer says it is (None:
/// no encoding there is).
fn encoded(text: &str, encoding: u32) -> Option<(Vec<u8>, u32)> {
    let units = text.encode_utf16().count() as u32;
    Some(match encoding {
        0 => (text.as_bytes().to_vec(), text.len() as u32),
        1 => (text.encode_utf16().flat_map(u16::to_le_bytes).collect(), units),
        2 => (text.encode_utf16().flat_map(u16::to_be_bytes).collect(), units),
        _ => return None,
    })
}

/// A GUID's bytes with its fields the other way round: Windows writes the
/// last eight as one number too.
fn guid_big_endian(guid: &[u8]) -> Vec<u8> {
    [&guid[..4], &guid[4..6], &guid[6..8], &guid[8..16]].iter().flat_map(|field| field.iter().rev().copied()).collect()
}

fn writer_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let state = with(ctx, id, |o| match &o.what {
        What::Writer { bytes, stream, little_endian, order, encoding } => Some((o.closed, bytes.len() as u32, *stream, *little_endian, *order, *encoding)),
        _ => None,
    });
    let Some((closed, unstored, stream, little_endian, order, encoding)) = state.flatten() else {
        return E_UNEXPECTED;
    };
    if closed {
        match method {
            "get_UnstoredBufferLength" => put_u32(memory, arg(1), 0),
            "DetachBuffer" | "DetachStream" | "StoreAsync" | "FlushAsync" => put_ptr(memory, arg(1), 0),
            _ => {}
        }
        return RO_E_CLOSED;
    }
    let number = |value: u64, size: usize| -> Vec<u8> {
        if little_endian { value.to_le_bytes()[..size].to_vec() } else { value.to_be_bytes()[8 - size..].to_vec() }
    };
    // (A FLOAT or DOUBLE is a 64-bit caller's second argument: XMM1, or
    // ARM64's first floating-point register.)
    let float = if memory.ptr_size() == 4 { wide_arg(memory, a, 1) } else { memory.xmm(usize::from(!memory.is_arm64())) };
    let more = match method {
        "get_UnstoredBufferLength" => {
            put_u32(memory, arg(1), unstored);
            return S_OK;
        }
        "get_UnicodeEncoding" => {
            put_u32(memory, arg(1), encoding);
            return S_OK;
        }
        "get_ByteOrder" => {
            put_u32(memory, arg(1), order);
            return S_OK;
        }
        "put_UnicodeEncoding" | "put_ByteOrder" => {
            with(ctx, id, |o| {
                if let What::Writer { little_endian, order, encoding, .. } = &mut o.what {
                    if method == "put_ByteOrder" {
                        *order = arg(1) as u32;
                        *little_endian = *order == 0;
                    } else {
                        *encoding = arg(1) as u32;
                    }
                }
            });
            return S_OK;
        }
        "WriteByte" => vec![arg(1) as u8],
        "WriteBoolean" => vec![u8::from(arg(1) as u8 != 0)],
        "WriteBytes" => {
            let count = arg(1) as u32;
            if count == 0 {
                return S_OK;
            }
            if u64::from(count) > MOST {
                return E_OUTOFMEMORY;
            }
            match memory.read_bytes_at(arg(2), count as usize).filter(|_| arg(2) != 0) {
                Some(bytes) => bytes,
                None => return E_POINTER,
            }
        }
        "WriteBuffer" if arg(1) == 0 => return S_OK,
        "WriteBuffer" | "WriteBufferRange" => {
            let Some((data, capacity, length)) = buffer_of(ctx, arg(1)) else {
                return if arg(1) == 0 { E_POINTER } else { E_NOTIMPL };
            };
            // (A range is one of the room, not only of what is in use.)
            let (start, count) = if method == "WriteBuffer" { (0, length) } else { (arg(2) as u32, arg(3) as u32) };
            if u64::from(start) + u64::from(count) > u64::from(capacity) {
                return E_INVALIDARG;
            }
            memory.read_bytes(data + start, count as usize).unwrap_or_default()
        }
        "WriteGuid" => {
            let bytes: Vec<u8> = if memory.ptr_size() == 4 {
                (1..5).flat_map(|i| (arg(i) as u32).to_le_bytes()).collect()
            } else if memory.is_arm64() {
                (1..3).flat_map(|i| arg(i).to_le_bytes()).collect()
            } else {
                memory.read_bytes_at(arg(1), 16).unwrap_or_else(|| vec![0; 16])
            };
            if little_endian { bytes } else { guid_big_endian(&bytes) }
        }
        "WriteInt16" | "WriteUInt16" => number(arg(1), 2),
        "WriteInt32" | "WriteUInt32" => number(arg(1), 4),
        "WriteInt64" | "WriteUInt64" | "WriteDateTime" | "WriteTimeSpan" => number(wide_arg(memory, a, 1), 8),
        "WriteSingle" => number(float, 4),
        "WriteDouble" => number(float, 8),
        "WriteString" | "MeasureString" => {
            let text = hstring_text(memory, arg(1));
            let Some((bytes, length)) = encoded(&text, encoding) else {
                put_u32(memory, arg(2), 0);
                return E_UNEXPECTED;
            };
            put_u32(memory, arg(2), length);
            if method == "MeasureString" {
                return S_OK;
            }
            bytes
        }
        "DetachBuffer" => {
            let bytes = with(ctx, id, |o| if let What::Writer { bytes, .. } = &mut o.what { std::mem::take(bytes) } else { Vec::new() });
            return new_buffer(ctx, memory, &bytes.unwrap_or_default(), arg(1));
        }
        "DetachStream" => {
            // (The writer's reference goes with it.)
            with(ctx, id, |o| if let What::Writer { stream, .. } = &mut o.what { *stream = 0 });
            put_ptr(memory, arg(1), stream);
            return S_OK;
        }
        "StoreAsync" => return store(ctx, memory, id, stream, arg(1)),
        // (It does not store: what was written stays with the writer.)
        "FlushAsync" => {
            if stream == 0 {
                return NO_STREAM;
            }
            return give_operation(ctx, memory, arg(1), AsyncBool, Outcome::Bool(true));
        }
        _ => return E_NOTIMPL,
    };
    if u64::from(unstored) + more.len() as u64 > MOST {
        return E_OUTOFMEMORY;
    }
    with(ctx, id, |o| if let What::Writer { bytes, .. } = &mut o.what { bytes.extend(more) });
    S_OK
}

/// StoreAsync: what the writer has goes to where its stream is.
fn store(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, stream: u64, out: u64) -> u64 {
    let into = object_at(ctx, stream);
    let bytes = with(ctx, id, |o| if let What::Writer { bytes, .. } = &o.what { bytes.clone() } else { Vec::new() }).unwrap_or_default();
    let result = match into {
        Some(into) => write_stream(ctx, into, &bytes),
        None if stream == 0 => Err(NO_STREAM),
        None => Err(E_NOTIMPL),
    };
    match result {
        Ok(count) => {
            with(ctx, id, |o| if let What::Writer { bytes, .. } = &mut o.what { bytes.clear() });
            give_operation(ctx, memory, out, AsyncU32, Outcome::U32(count))
        }
        Err(error) => {
            put_ptr(memory, out, 0);
            error
        }
    }
}

/// Bytes put at a stream's position, which moves on.
fn write_stream(ctx: &ApiContext, id: u32, data: &[u8]) -> Result<u32, u64> {
    with(ctx, id, |o| {
        if o.closed {
            return Err(RO_E_CLOSED);
        }
        let What::Stream { bytes, position, .. } = &mut o.what else {
            return Err(E_NOTIMPL);
        };
        let end = position.saturating_add(data.len() as u64);
        if data.is_empty() {
            return Ok(0);
        }
        if end > MOST {
            return Err(E_OUTOFMEMORY);
        }
        let mut bytes = bytes.borrow_mut();
        if bytes.len() < end as usize {
            bytes.resize(end as usize, 0);
        }
        bytes[*position as usize..end as usize].copy_from_slice(data);
        *position = end;
        Ok(data.len() as u32)
    })
    .unwrap_or(Err(E_NOTIMPL))
}

/// Up to `count` bytes from a stream's position, which moves on.
fn read_stream(ctx: &ApiContext, id: u32, count: u32) -> Vec<u8> {
    with(ctx, id, |o| {
        let What::Stream { bytes, position, .. } = &mut o.what else {
            return Vec::new();
        };
        let bytes = bytes.borrow();
        let from = (*position).min(bytes.len() as u64) as usize;
        let to = (from + count as usize).min(bytes.len());
        *position += (to - from) as u64;
        bytes[from..to].to_vec()
    })
    .unwrap_or_default()
}

/// One of these buffers: where its bytes are, its room and its length.
fn buffer_of(ctx: &ApiContext, pointer: u64) -> Option<(u32, u32, u32)> {
    with(ctx, object_at(ctx, pointer)?, |o| match o.what {
        What::Buffer { data, capacity, length } => Some((data, capacity, length)),
        _ => None,
    })
    .flatten()
}

/// An IBuffer of `bytes` at `out`, with some room more, as Windows' has.
fn new_buffer(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8], out: u64) -> u64 {
    let length = bytes.len() as u32;
    let capacity = (length / 256 + 1) * 256;
    let data = ctx.shared.borrow_mut().heap.alloc(capacity).unwrap_or(0);
    if data == 0 {
        put_ptr(memory, out, 0);
        return E_OUTOFMEMORY;
    }
    let _ = memory.fill_bytes(data, 0, capacity as usize);
    let _ = memory.write_bytes(data, bytes);
    give(ctx, memory, out, Buffer, What::Buffer { data, capacity, length })
}

fn buffer_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, method: &str, value: u64) -> u64 {
    let Some((data, room, used)) = with(ctx, id, |o| if let What::Buffer { data, capacity, length } = o.what { Some((data, capacity, length)) } else { None }).flatten() else {
        return E_UNEXPECTED;
    };
    match method {
        "get_Capacity" => put_u32(memory, value, room),
        "get_Length" => put_u32(memory, value, used),
        "put_Length" if value as u32 > room => return E_INVALIDARG,
        "put_Length" => {
            with(ctx, id, |o| if let What::Buffer { length, .. } = &mut o.what { *length = value as u32 });
        }
        _ => put_ptr(memory, value, u64::from(data)),
    }
    S_OK
}

fn stream_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, method: &str, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let state = with(ctx, id, |o| if let What::Stream { bytes, position, .. } = &o.what { Some((o.closed, bytes.clone(), *position)) } else { None });
    let Some((closed, bytes, position)) = state.flatten() else {
        return E_UNEXPECTED;
    };
    let wide = wide_arg(memory, a, 1);
    // The out after a 64-bit argument.
    let after = arg(if memory.ptr_size() == 8 { 2 } else { 3 });
    let part = |part: Part, position: u64| What::Stream { part, bytes: bytes.clone(), position };
    if closed {
        match method {
            "get_Size" => {
                let _ = memory.write_u64_at(arg(1), 0);
            }
            "get_Position" => {
                let _ = memory.write_u64_at(arg(1), position);
            }
            "ReadAsync" => put_ptr(memory, arg(4), 0),
            "WriteAsync" => put_ptr(memory, arg(2), 0),
            "GetInputStreamAt" | "GetOutputStreamAt" => put_ptr(memory, after, 0),
            "CloneStream" | "FlushAsync" | "get_ContentType" => put_ptr(memory, arg(1), 0),
            _ => {}
        }
        return RO_E_CLOSED;
    }
    match method {
        "get_Size" => {
            let _ = memory.write_u64_at(arg(1), bytes.borrow().len() as u64);
        }
        "get_Position" => {
            let _ = memory.write_u64_at(arg(1), position);
        }
        "put_Size" => {
            if wide > MOST {
                return E_OUTOFMEMORY;
            }
            bytes.borrow_mut().resize(wide as usize, 0);
        }
        "Seek" => {
            with(ctx, id, |o| if let What::Stream { position, .. } = &mut o.what { *position = wide });
        }
        "get_CanRead" | "get_CanWrite" => {
            let _ = memory.write_bytes_at(arg(1), &[1]);
        }
        "GetInputStreamAt" => return give(ctx, memory, after, Input, part(Part::Input, wide)),
        "GetOutputStreamAt" => return give(ctx, memory, after, Output, part(Part::Output, wide)),
        "CloneStream" => return give(ctx, memory, arg(1), Random, part(Part::Clone, 0)),
        "get_ContentType" => put_ptr(memory, arg(1), 0),
        "FlushAsync" => return give_operation(ctx, memory, arg(1), AsyncBool, Outcome::Bool(true)),
        // (buffer, &operation)
        "WriteAsync" => {
            let written = match buffer_of(ctx, arg(1)) {
                Some((data, _, length)) => {
                    let data = memory.read_bytes(data, length as usize).unwrap_or_default();
                    write_stream(ctx, id, &data)
                }
                None if arg(1) == 0 => Err(E_POINTER),
                None => Err(E_NOTIMPL),
            };
            return match written {
                Ok(count) => give_operation(ctx, memory, arg(2), AsyncWrite, Outcome::U32(count)),
                Err(error) => {
                    put_ptr(memory, arg(2), 0);
                    error
                }
            };
        }
        // (buffer, count, options, &operation): the buffer comes back
        // with what was read, less at the stream's end.
        "ReadAsync" => {
            let count = arg(2) as u32;
            let Some((data, capacity, _)) = buffer_of(ctx, arg(1)) else {
                put_ptr(memory, arg(4), 0);
                return if arg(1) == 0 { E_POINTER } else { E_NOTIMPL };
            };
            let outcome = if count > capacity {
                Outcome::Failed(E_INVALIDARG)
            } else {
                let read = read_stream(ctx, id, count);
                let _ = memory.write_bytes(data, &read);
                if let Some(buffer) = object_at(ctx, arg(1)) {
                    with(ctx, buffer, |o| if let What::Buffer { length, .. } = &mut o.what { *length = read.len() as u32 });
                }
                hold(ctx, memory, arg(1));
                Outcome::Object(arg(1))
            };
            return give_operation(ctx, memory, arg(4), AsyncRead, outcome);
        }
        _ => return E_NOTIMPL,
    }
    S_OK
}

/// OpenReadAsync of a reference: a stream of the same bytes, from their
/// start.
fn open_read(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, out: u64) -> u64 {
    let source = with(ctx, id, |o| if let What::Reference { stream } = o.what { stream } else { 0 }).unwrap_or(0);
    let bytes = object_at(ctx, source).and_then(|source| with(ctx, source, |o| if let What::Stream { bytes, .. } = &o.what { Some(bytes.clone()) } else { None })).flatten();
    let Some(bytes) = bytes else {
        put_ptr(memory, out, 0);
        return E_NOTIMPL;
    };
    let opened = new_object(ctx, What::Stream { part: Part::Opened, bytes, position: 0 });
    let opened = pointer(ctx, memory, opened, Typed);
    give_operation(ctx, memory, out, AsyncOpen, Outcome::Object(opened))
}

/// A method of an operation or its IAsyncInfo; `this` is the pointer the
/// program called it through.
fn operation_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u32, this: u64, method: &str, value: u64) -> u64 {
    let state = with(ctx, id, |o| if let What::Operation { outcome, handler, progress, .. } = o.what { Some((o.closed, outcome, handler, progress)) } else { None });
    let Some((closed, outcome, handler, progress)) = state.flatten() else {
        return E_UNEXPECTED;
    };
    // AsyncStatus: Completed, or Error.
    let (status, error) = match outcome {
        Outcome::Failed(error) => (3, error),
        _ => (1, S_OK),
    };
    match method {
        "get_Id" => put_u32(memory, value, id),
        "get_Status" => put_u32(memory, value, status),
        "get_ErrorCode" => put_u32(memory, value, error as u32),
        "Cancel" => {}
        "Close" => {
            with(ctx, id, |o| o.closed = true);
        }
        "put_Completed" | "put_Progress" => {
            let held = if method == "put_Completed" { handler } else { progress };
            if held != 0 {
                return E_ILLEGAL_DELEGATE_ASSIGNMENT;
            }
            if value == 0 {
                return E_POINTER;
            }
            hold(ctx, memory, value);
            with(ctx, id, |o| {
                if let What::Operation { handler, progress, .. } = &mut o.what {
                    *(if method == "put_Completed" { handler } else { progress }) = value;
                }
            });
            if method == "put_Completed" {
                // Its Invoke(operation, status): the fourth method.
                call_program(memory, value, 3, &[this, u64::from(status)]);
            }
        }
        "get_Completed" | "get_Progress" => {
            let held = if method == "get_Completed" { handler } else { progress };
            hold(ctx, memory, held);
            put_ptr(memory, value, held);
        }
        "GetResults" => {
            let result = if closed { E_ILLEGAL_METHOD_CALL } else { error };
            match outcome {
                Outcome::U32(count) => put_u32(memory, value, if closed { 0 } else { count }),
                Outcome::Bool(yes) => {
                    let _ = memory.write_bytes_at(value, &[u8::from(yes && !closed)]);
                }
                Outcome::Object(object) if !closed => {
                    hold(ctx, memory, object);
                    put_ptr(memory, value, object);
                }
                _ => put_ptr(memory, value, 0),
            }
            return result;
        }
        _ => return E_NOTIMPL,
    }
    S_OK
}

#[cfg(test)]
mod tests;
