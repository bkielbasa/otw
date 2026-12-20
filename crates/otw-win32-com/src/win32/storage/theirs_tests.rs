//! Tests of copies into a program's own IStorage (#687).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};
use super::test_helpers::*;

// ── #687: copies into a program's own IStorage, open elements
// reverted, modification times kept, a file root's times ──

const E_NOTIMPL: u32 = 0x8000_4001;
/// Where the program's storages' and streams' vtables are, its objects,
/// and the addresses its methods are called at (storage, stream).
const STG_VTABLE: u32 = 0x6800_0000;
const STM_VTABLE: u32 = 0x6800_0100;
const OBJECTS: u32 = 0x6900_0000;
const STG_METHODS: u32 = 0x6A00_0000;
const STM_METHODS: u32 = 0x6A00_1000;

/// An element of the program's storage.
#[derive(Debug, Clone, PartialEq)]
enum Theirs {
    Stream(Vec<u8>),
    Storage(u32),
}

/// One of the program's IStorages: what it holds, or the storage of
/// OTW's it forwards to (an OLE container's wrapper).
#[derive(Debug, Default)]
struct TheirStorage {
    clsid: [u8; 16],
    state_bits: u32,
    elements: Vec<(String, Theirs)>,
    wraps: Option<u32>,
    refs: u32,
}

/// A program with IStorage and IStream implementations of its own,
/// called through their vtables as ole32 calls them: each call
/// written down.
struct Program {
    memory: Sparse,
    ctx: ApiContext,
    storages: std::collections::BTreeMap<u32, TheirStorage>,
    /// Each stream: its storage and name, or the stream of OTW's it
    /// forwards to.
    streams: std::collections::BTreeMap<u32, (u32, String, Option<u32>, u32)>,
    next: u32,
    calls: Vec<String>,
    /// What its SetClass and SetStateBits answer.
    set_class: u32,
    set_state_bits: u32,
}

impl Program {
    fn new(ctx: &ApiContext, memory: Sparse) -> Self {
        let mut program = Program { memory, ctx: ctx.clone(), storages: Default::default(), streams: Default::default(), next: OBJECTS, calls: Vec::new(), set_class: 0, set_state_bits: 0 };
        let step = program.memory.ptr_size();
        for slot in 0..18 {
            program.memory.write_ptr(STG_VTABLE + slot * step, u64::from(STG_METHODS + slot)).unwrap();
        }
        for slot in 0..14 {
            program.memory.write_ptr(STM_VTABLE + slot * step, u64::from(STM_METHODS + slot)).unwrap();
        }
        program
    }

    fn object(&mut self, vtable: u32) -> u32 {
        let at = self.next;
        self.next += 16;
        self.memory.write_ptr(at, u64::from(vtable)).unwrap();
        at
    }

    /// A new storage of its own (wrapping one of OTW's).
    fn storage(&mut self, wraps: Option<u32>) -> u32 {
        let at = self.object(STG_VTABLE);
        self.storages.insert(at, TheirStorage { wraps, refs: 1, ..TheirStorage::default() });
        at
    }

    fn x64(&self) -> bool {
        self.memory.ptr_size() == 8
    }

    /// One of OTW's methods, called as the program calls it.
    fn ole(&mut self, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx.clone();
        super::dispatch(&ctx, self, name, args, super::method_args(name).unwrap()).unwrap().value
    }

    fn wide(&mut self, at: u64) -> String {
        crate::win32::nt6::testing::read_wide(&mut self.memory, at as u32)
    }

    fn element(&self, storage: u32, name: &str) -> Option<Theirs> {
        self.storages[&storage].elements.iter().find(|(have, _)| have == name).map(|(_, e)| e.clone())
    }

    fn put(&mut self, storage: u32, name: &str, element: Theirs) {
        let elements = &mut self.storages.get_mut(&storage).unwrap().elements;
        elements.retain(|(have, _)| have != name);
        elements.push((name.to_owned(), element));
    }

    fn storage_call(&mut self, this: u32, slot: u32, a: &[u64]) -> u64 {
        let wraps = self.storages[&this].wraps;
        match slot {
            2 => {
                let storage = self.storages.get_mut(&this).unwrap();
                storage.refs -= 1;
                self.calls.push("Release storage".into());
                // (The last: the storage it wraps let go too, so it
                // is not left open there, #720.)
                if let (0, Some(inner)) = (self.storages[&this].refs, wraps) {
                    self.ole("Stg_Release", &[inner]);
                }
                u64::from(self.storages[&this].refs)
            }
            // CreateStream(name, mode, 0, 0, &stream), CreateStorage.
            3 | 5 => {
                let (name, mode) = (self.wide(a[0]), a[1] as u32);
                let kind = if slot == 3 { "CreateStream" } else { "CreateStorage" };
                self.calls.push(format!("{kind} {name} {mode:#x}"));
                let made = if let Some(inner) = wraps {
                    // Forwarded to OTW's storage it wraps.
                    let hr = self.ole(if slot == 3 { "Stg_CreateStream" } else { "Stg_CreateStorage" }, &[inner, a[0] as u32, mode, 0, 0, OUT as u32]);
                    if hr != 0 {
                        return u64::from(hr);
                    }
                    let theirs = self.memory.read_ptr(OUT as u32).unwrap() as u32;
                    if slot == 3 {
                        let stream = self.object(STM_VTABLE);
                        self.streams.insert(stream, (this, name, Some(theirs), 1));
                        stream
                    } else {
                        self.storage(Some(theirs))
                    }
                } else {
                    if self.element(this, &name).is_some() && mode & 0x1000 == 0 {
                        return 0x8003_0050;
                    }
                    if slot == 3 {
                        self.put(this, &name, Theirs::Stream(Vec::new()));
                        let stream = self.object(STM_VTABLE);
                        self.streams.insert(stream, (this, name, None, 1));
                        stream
                    } else {
                        let storage = self.storage(None);
                        self.put(this, &name, Theirs::Storage(storage));
                        storage
                    }
                };
                self.memory.write_ptr(a[4] as u32, u64::from(made)).unwrap();
                0
            }
            // OpenStorage(name, NULL, mode, NULL, 0, &storage).
            6 => {
                let name = self.wide(a[0]);
                self.calls.push(format!("OpenStorage {name} {:#x}", a[2]));
                let Some(Theirs::Storage(storage)) = self.element(this, &name) else { return 0x8003_0002 };
                self.storages.get_mut(&storage).unwrap().refs += 1;
                self.memory.write_ptr(a[5] as u32, u64::from(storage)).unwrap();
                0
            }
            15 => {
                let clsid: [u8; 16] = self.memory.read_bytes(a[0] as u32, 16).unwrap().try_into().unwrap();
                self.calls.push(format!("SetClass {}", clsid[0]));
                if self.set_class == 0 {
                    self.storages.get_mut(&this).unwrap().clsid = clsid;
                    if let Some(inner) = wraps {
                        return u64::from(self.ole("Stg_SetClass", &[inner, a[0] as u32]));
                    }
                }
                u64::from(self.set_class)
            }
            16 => {
                self.calls.push(format!("SetStateBits {:#x} {:#x}", a[0], a[1]));
                if self.set_state_bits == 0 {
                    self.storages.get_mut(&this).unwrap().state_bits = a[0] as u32;
                    if let Some(inner) = wraps {
                        return u64::from(self.ole("Stg_SetStateBits", &[inner, a[0] as u32, a[1] as u32]));
                    }
                }
                u64::from(self.set_state_bits)
            }
            _ => u64::from(E_NOTIMPL),
        }
    }

    fn stream_call(&mut self, this: u32, slot: u32, a: &[u64]) -> u64 {
        let (storage, name, wraps, _) = self.streams[&this].clone();
        match slot {
            2 => {
                self.calls.push(format!("Release {name}"));
                if let Some(inner) = wraps {
                    self.ole("Stm_Release", &[inner]);
                }
                let entry = self.streams.get_mut(&this).unwrap();
                entry.3 -= 1;
                u64::from(entry.3)
            }
            // Write(buffer, count, &written).
            4 => {
                let bytes = self.memory.read_bytes(a[0] as u32, a[1] as usize).unwrap();
                self.calls.push(format!("Write {name} {}", bytes.len()));
                if let Some(inner) = wraps {
                    return u64::from(self.ole("Stm_Write", &[inner, a[0] as u32, a[1] as u32, a[2] as u32]));
                }
                let Some(Theirs::Stream(mut data)) = self.element(storage, &name) else { panic!("{name}") };
                data.extend(&bytes);
                self.put(storage, &name, Theirs::Stream(data));
                self.memory.write_u32(a[2] as u32, bytes.len() as u32).unwrap();
                0
            }
            // SetSize(size): one register, or two halves on a 32-bit stack.
            6 => {
                let size = if self.x64() { a[0] } else { a[0] | a[1] << 32 };
                self.calls.push(format!("SetSize {name} {size}"));
                if let Some(inner) = wraps {
                    return u64::from(self.ole("Stm_SetSize", &[inner, size as u32, (size >> 32) as u32]));
                }
                0
            }
            _ => u64::from(E_NOTIMPL),
        }
    }
}

impl GuestMemory for Program {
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
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let (func, this) = (func as u32, args[0] as u32);
        Some(if (STM_METHODS..STM_METHODS + 14).contains(&func) {
            self.stream_call(this, func - STM_METHODS, &args[1..])
        } else {
            assert!((STG_METHODS..STG_METHODS + 18).contains(&func), "{func:#x}");
            self.storage_call(this, func - STG_METHODS, &args[1..])
        })
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(func.into(), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|value| value as u32)
    }
}

/// A storage of OTW's with a stream, a big stream, one left out and a
/// sub-storage, each with a CLSID and state bits.
fn source(ctx: &ApiContext, m: &mut Sparse, x64: bool) -> u64 {
    let source = scratch(ctx, m, x64);
    put_stream(ctx, m, x64, source, "One", b"1");
    put_stream(ctx, m, x64, source, "Big", &large());
    put_stream(ctx, m, x64, source, "Two", b"2");
    let sub = put_storage(ctx, m, x64, source, "Sub");
    put_stream(ctx, m, x64, sub, "Deep", b"deep");
    m.write_bytes(BUFFER as u32, &[4; 16]).unwrap();
    assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[sub, BUFFER]), S_OK);
    assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[sub, 0x44, 0xFF]), S_OK);
    assert_eq!(ole(ctx, m, x64, "Stg_Release", &[sub]), 0);
    m.write_bytes(BUFFER as u32, &[6; 16]).unwrap();
    assert_eq!(ole(ctx, m, x64, "Stg_SetClass", &[source, BUFFER]), S_OK);
    assert_eq!(ole(ctx, m, x64, "Stg_SetStateBits", &[source, 0x66, 0xFF]), S_OK);
    source
}

#[test]
fn copy_to_a_programs_own_storage_goes_through_its_methods() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let source = source(ctx, &mut m, x64) as u32;
        // An SNB leaving "Two" out.
        let two = named(&mut m, NAME, "Two");
        let ptr = if x64 { 8 } else { 4 };
        m.write_ptr(0x700, two).unwrap();
        m.write_ptr(0x700 + ptr, 0).unwrap();
        let mut program = Program::new(ctx, m);
        let dest = program.storage(None);
        // It holds a "Sub" already: opened when CreateStorage finds it.
        let theirs = program.storage(None);
        program.put(dest, "Sub", Theirs::Storage(theirs));
        assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0x700, dest]), 0, "x64 {x64}");
        // As ole32 calls them: the CLSID and state bits first, each
        // element in order, each stream made with STGM_CREATE, sized and
        // written, each storage with STGM_FAILIFTHERE (else opened) and
        // copied into the same way; each released.
        assert_eq!(
            program.calls,
            [
                "SetClass 6", "SetStateBits 0x66 0xffffffff",
                "CreateStream Big 0x1011", "SetSize Big 5000", "Write Big 4096", "Write Big 904", "Release Big",
                "CreateStream One 0x1011", "SetSize One 1", "Write One 1", "Release One",
                "CreateStorage Sub 0x11", "OpenStorage Sub 0x11", "SetClass 4", "SetStateBits 0x44 0xffffffff",
                "CreateStream Deep 0x1011", "SetSize Deep 4", "Write Deep 4", "Release Deep", "Release storage",
            ],
            "x64 {x64}"
        );
        assert_eq!(program.element(dest, "Big"), Some(Theirs::Stream(large())));
        assert_eq!(program.element(dest, "One"), Some(Theirs::Stream(b"1".to_vec())));
        assert_eq!(program.element(dest, "Two"), None, "left out");
        assert_eq!(program.element(theirs, "Deep"), Some(Theirs::Stream(b"deep".to_vec())));
        assert_eq!((program.storages[&dest].clsid, program.storages[&dest].state_bits), ([6; 16], 0x66));
        assert_eq!((program.storages[&theirs].clsid, program.storages[&theirs].state_bits, program.storages[&theirs].refs), ([4; 16], 0x44, 1));

        // IID_IStorage left out: its streams only.
        let other = program.storage(None);
        program.memory.write_bytes(0x780, &super::IID_ISTORAGE).unwrap();
        program.calls.clear();
        assert_eq!(program.ole("Stg_CopyTo", &[source, 1, 0x780, 0, other]), 0);
        let names: Vec<_> = program.storages[&other].elements.iter().map(|(name, _)| name.clone()).collect();
        assert_eq!(names, ["Big", "One", "Two"]);
        // State bits it does not keep (STG_E_INVALIDFUNCTION): copied on.
        let keeps_none = program.storage(None);
        program.set_state_bits = 0x8003_0001;
        assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0, keeps_none]), 0);
        assert_eq!(program.storages[&keeps_none].elements.len(), 4);
        // Another failure stops it, and is the answer.
        let refuses = program.storage(None);
        program.set_state_bits = 0;
        program.set_class = E_NOTIMPL;
        program.calls.clear();
        assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0, refuses]), E_NOTIMPL);
        assert_eq!(program.calls, ["SetClass 6"]);
    }
}

#[test]
fn move_element_to_a_programs_own_storage_makes_it_there() {
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let source = source(ctx, &mut m, x64) as u32;
        let mut program = Program::new(ctx, m);
        let dest = program.storage(None);
        let move_to = |program: &mut Program, name: &str, new: &str, flags: u32| {
            let (a, b) = (named(&mut program.memory, NAME, name), named(&mut program.memory, NAME2, new));
            program.ole("Stg_MoveElementTo", &[source, a as u32, dest, b as u32, flags])
        };
        // A stream moved: made there without STGM_CREATE and written,
        // gone here.
        assert_eq!(move_to(&mut program, "big", "Moved", 0), 0, "x64 {x64}");
        assert_eq!(program.calls, ["CreateStream Moved 0x11", "Write Moved 4096", "Write Moved 904", "Release Moved"]);
        assert_eq!(program.element(dest, "Moved"), Some(Theirs::Stream(large())));
        // Onto a name it holds: its answer; nothing moved.
        assert_eq!(move_to(&mut program, "One", "Moved", 0), STG_E_FILEALREADYEXISTS as u32);
        // Copied: STGM_CREATE, it takes the place; kept here.
        program.calls.clear();
        assert_eq!(move_to(&mut program, "One", "Moved", 1), 0);
        assert_eq!(program.calls, ["CreateStream Moved 0x1011", "Write Moved 1", "Release Moved"]);
        assert_eq!(program.element(dest, "Moved"), Some(Theirs::Stream(b"1".to_vec())));
        // A storage moved: made there, copied into as CopyTo copies.
        program.calls.clear();
        assert_eq!(move_to(&mut program, "Sub", "Folder", 0), 0);
        assert_eq!(program.calls[..3], ["CreateStorage Folder 0x11", "SetClass 4", "SetStateBits 0x44 0xffffffff"]);
        let Some(Theirs::Storage(folder)) = program.element(dest, "Folder") else { panic!("no Folder") };
        assert_eq!(program.element(folder, "Deep"), Some(Theirs::Stream(b"deep".to_vec())));
        let names: Vec<String> = {
            let mut m = program.memory;
            let names = enum_names(ctx, &mut m, x64, source as u64);
            program.memory = m;
            names
        };
        assert_eq!(names, ["One", "Two"]);
    }
}

#[test]
fn a_programs_storage_wrapping_one_of_otws_gets_the_copy_through_it() {
    // An OLE container's storage wrapper: each of its methods calls
    // the storage of OTW's it wraps, so the copy calls back in.
    for (ctx, mut m, x64) in programs() {
        let ctx = &ctx;
        let source = source(ctx, &mut m, x64) as u32;
        let inner = scratch(ctx, &mut m, x64);
        let mut program = Program::new(ctx, m);
        let wrapper = program.storage(Some(inner as u32));
        assert_eq!(program.ole("Stg_CopyTo", &[source, 0, 0, 0, wrapper]), 0, "x64 {x64}");
        let a = named(&mut program.memory, NAME, "One");
        let b = named(&mut program.memory, NAME2, "Again");
        assert_eq!(program.ole("Stg_MoveElementTo", &[source, a as u32, wrapper, b as u32, 1]), 0);
        let mut m = program.memory;
        assert_eq!(enum_names(ctx, &mut m, x64, inner), ["Big", "One", "Sub", "Two", "Again"]);
        assert_eq!(get_stream(ctx, &mut m, x64, inner, "Big"), Ok(large()));
        m.write_bytes(BUFFER as u32, &[0; 16]).unwrap();
        assert_eq!(ole(ctx, &mut m, x64, "ReadClassStg", &[inner, BUFFER]), S_OK);
        assert_eq!(m.read_bytes(BUFFER as u32, 16).unwrap(), [6; 16]);
        let at = named(&mut m, NAME2, "Sub");
        assert_eq!(ole(ctx, &mut m, x64, "Stg_OpenStorage", &[inner, at, 0, STGM_READ_EXCL, 0, 0, OUT]), S_OK);
        let sub = out(&mut m);
        assert_eq!(get_stream(ctx, &mut m, x64, sub, "Deep"), Ok(b"deep".to_vec()));
        assert_eq!(ole(ctx, &mut m, x64, "Stg_Stat", &[sub, STATS, 1]), S_OK);
        assert_eq!((read_stat(&mut m, x64, STATS).clsid, read_stat(&mut m, x64, STATS).state_bits), ([4; 16], 0x44));
        assert_eq!(ole(ctx, &mut m, x64, "Stg_Release", &[sub]), 0);
    }
}
