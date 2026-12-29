//! The Task Scheduler's methods with a 64-bit program's BSTRs, VARIANTs
//! and outs above 4 GiB (#2246): the answers are those below 4 GiB, and
//! nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::store::tests::Drive;
use super::*;
use crate::win32::nt6::testing::High;

const LOW: u64 = 0x0050_0000;
const HIGH: u64 = 0x8_0001_0000;
/// An out pointer as it was.
const UNTOUCHED: u64 = 0xDEAD_BEEF_DEAD_BEEF;

struct Program {
    ctx: ApiContext,
    m: High,
    /// Where the next string, VARIANT or out goes.
    next: u64,
}

impl Program {
    fn new(base: u64) -> Self {
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
        ctx.builtin = std::rc::Rc::new(procs);
        Self { ctx, m: High::new(), next: base }
    }

    fn put(&mut self, bytes: &[u8]) -> u64 {
        let at = self.next;
        self.next += (bytes.len() as u64 + 31) & !15;
        self.m.write_bytes_at(at, bytes).unwrap();
        at
    }

    fn bstr(&mut self, text: &str) -> u64 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let bytes = [&(units.len() as u32 - 2).to_le_bytes()[..], &units].concat();
        self.put(&bytes) + 4
    }

    fn variant(&mut self, vt: u16, value: u64) -> u64 {
        let bytes = [&u64::from(vt).to_le_bytes()[..], &value.to_le_bytes(), &[0; 8]].concat();
        self.put(&bytes)
    }

    fn call(&mut self, object: u64, method: &str, args: &[u64]) -> u64 {
        let face = *self.ctx.shared.borrow().ext.get::<State>().faces.get(&(object as u32)).expect("an object");
        let slots = [&[object], args].concat();
        call(&self.ctx, &mut self.m, &entry_name(face, method), &slots).unwrap_or_else(|| panic!("{method}")).wide.unwrap()
    }

    /// What a method gives through its last argument.
    fn get(&mut self, object: u64, method: &str, args: &[u64]) -> u64 {
        let out = self.put(&UNTOUCHED.to_le_bytes());
        assert_eq!(self.call(object, method, &[args, &[out]].concat()), S_OK, "{method}");
        let value = self.m.read_u64_at(out).unwrap();
        assert_ne!(value, UNTOUCHED, "{method}");
        value
    }

    fn text(&mut self, object: u64, method: &str) -> String {
        let at = self.get(object, method, &[]);
        String::from_utf16_lossy(&unicode::read_wstr_at(&mut self.m, at))
    }
}

/// A task made, given its texts and registered, and read back.
fn registered(p: &mut Program) -> Vec<String> {
    // (CoCreateInstance's own out is another function's.)
    create(&p.ctx, &mut p.m, &guid_bytes("2FABA4C7-4DA9-4013-9697-20CC3FD40F85"), 0x0040_0000);
    let service = p.m.read_u64_at(0x0040_0000).unwrap();
    let empty = p.variant(0, 0);
    assert_eq!(p.call(service, "Connect", &[empty; 4]), S_OK);
    let root = p.bstr("\\");
    let root = p.get(service, "GetFolder", &[root]);
    let vendor = p.bstr("Mozilla");
    let folder = p.get(root, "CreateFolder", &[vendor, empty]);
    let task = p.get(service, "NewTask", &[0]);
    let registration = p.get(task, "get_RegistrationInfo", &[]);
    let author = p.bstr("An author");
    assert_eq!(p.call(registration, "put_Author", &[author]), S_OK);
    let actions = p.get(task, "get_Actions", &[]);
    let action = p.get(actions, "Create", &[0]);
    let iid = p.put(&guid_bytes("4C3D624D-FD6B-49A3-B9B7-09CB3CD3F047"));
    let exec = p.get(action, "QueryInterface", &[iid]);
    let path = p.bstr("C:\\Program Files\\app.exe");
    assert_eq!(p.call(exec, "put_Path", &[path]), S_OK);
    let name = p.bstr("A task");
    // TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN.
    p.get(folder, "RegisterTaskDefinition", &[name, task, 6, empty, empty, 3, empty]);
    let found = p.get(folder, "GetTask", &[name]);
    let folders = p.get(root, "GetFolders", &[0]);
    let count = p.get(folders, "get_Count", &[]) as u32;
    let by_name = p.variant(8, vendor);
    let folder = p.get(folders, "get_Item", &[by_name]);
    vec![p.text(found, "get_Path"), p.text(registration, "get_Author"), p.text(exec, "get_Path"), p.text(folder, "get_Name"), count.to_string()]
}

#[test]
fn a_task_is_registered_from_strings_and_variants_above_4_gib() {
    for (tag, base) in [("task-low", LOW), ("task-high", HIGH)] {
        let _drive = Drive::new(tag);
        let mut p = Program::new(base);
        assert_eq!(registered(&mut p), ["\\Mozilla\\A task", "An author", "C:\\Program Files\\app.exe", "Mozilla", "1"], "{tag}");
        let written: Vec<u32> = (0..0x3_0000u32).filter(|a| p.m.low.memory.0.contains_key(a)).take(4).collect();
        assert!(written.is_empty(), "written at the low halves: {written:x?}");
    }
}

/// An object above 4 GiB is none of OTW's, whatever is at its low half.
#[test]
fn an_object_above_4_gib_is_none_of_the_schedulers() {
    let _drive = Drive::new("task-object");
    let mut p = Program::new(HIGH);
    create(&p.ctx, &mut p.m, &guid_bytes("2FABA4C7-4DA9-4013-9697-20CC3FD40F85"), 0x0040_0000);
    let service = p.m.read_u64_at(0x0040_0000).unwrap();
    assert_eq!(p.call(service, "AddRef", &[]), 1);
    assert_eq!(p.call(service + 0x8_0000_0000, "AddRef", &[]), E_INVALIDARG);
}
