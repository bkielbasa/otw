//! `dinput8` against what Windows answered `dinput2928.c`
//! (`testdata/dinput2928-windows.txt`, #2928), in both pointer sizes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{High, Sparse};

const WINDOWS: &str = include_str!("testdata/dinput2928-windows.txt");

const CREATE: &str = "DirectInput8Create";
const MODULE: u64 = 0x40_0000;
const GUID: u64 = 0x9100;
const OUT: u64 = 0x9200;
const NOWHERE: u64 = 0x77;

const IDIRECTINPUT2W: &str = "5944E663-AA8A-11CF-BFC7-444553540000";
const NOT_ONE: &str = "12345678-1234-1234-0102-030405060708";
const JOYSTICK: &str = "6F1D2B70-D5A0-11CF-BFC7-444553540000";

fn context(x64: bool) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = std::rc::Rc::new(procs);
    ctx
}

struct Program {
    ctx: ApiContext,
    m: Sparse,
    lines: Vec<String>,
}

impl Program {
    fn new(ptr_size: u32) -> Self {
        let mut m = Sparse::new(ptr_size);
        let _ = m.write_bytes(MODULE as u32, b"MZ");
        Self { ctx: context(ptr_size == 8), m, lines: Vec::new() }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        call(&self.ctx, &mut self.m, name, args).unwrap().wide.unwrap()
    }

    fn method(&mut self, object: u64, name: &str, args: &[u64]) -> u64 {
        self.call(&entry_name(name), &[&[object], args].concat())
    }

    fn guid(&mut self, text: &str) -> u64 {
        let _ = self.m.write_bytes(GUID as u32, &guid_bytes(text));
        GUID
    }

    fn out(&mut self) -> u64 {
        self.m.read_ptr(OUT as u32).unwrap()
    }

    fn pointer(&mut self) -> &'static str {
        match self.out() {
            NOWHERE => "unwritten",
            0 => "null",
            _ => "some",
        }
    }

    fn create(&mut self, version: u64, module: u64, iid: &str) -> u64 {
        let iid = self.guid(iid);
        let _ = self.m.write_ptr(OUT as u32, NOWHERE);
        self.call(CREATE, &[module, version, iid, OUT, 0])
    }

    fn made(&mut self, what: &str, version: u64, module: u64, iid: &str) {
        let hr = self.create(version, module, iid);
        let line = format!("create {what}: {hr:08x} out {}", self.pointer());
        self.lines.push(line);
        self.let_go(hr);
    }

    /// The line of a Release of what the last call gave, if it gave any.
    fn let_go(&mut self, hr: u64) {
        if hr == S_OK {
            let object = self.out();
            let left = self.method(object, "Release", &[]);
            self.lines.push(format!("  release {left}"));
        }
    }

    fn asked(&mut self, object: u64, what: &str, iid: &str) {
        let iid = self.guid(iid);
        let _ = self.m.write_ptr(OUT as u32, NOWHERE);
        let hr = self.method(object, "QueryInterface", &[iid, OUT]);
        let same = u32::from(self.out() == object);
        let line = format!("query {what}: {hr:08x} out {} same {same}", self.pointer());
        self.lines.push(line);
        self.let_go(hr);
    }

    fn list(&mut self, object: u64, what: &str, kind: u64, flags: u64) {
        let hr = self.method(object, "EnumDevices", &[kind, 0x1234, 0x55, flags]);
        self.lines.push(format!("enum {what} kind {kind} flags {flags:x}: {hr:08x} listed 0"));
    }

    fn device(&mut self, object: u64, what: &str, guid: &str) {
        let guid = self.guid(guid);
        let _ = self.m.write_ptr(OUT as u32, NOWHERE);
        let hr = self.method(object, "CreateDevice", &[guid, OUT, 0]);
        let line = format!("device {what}: {hr:08x} out {}", self.pointer());
        self.lines.push(line);
        let hr = self.method(object, "GetDeviceStatus", &[guid]);
        self.lines.push(format!("status {what}: {hr:08x}"));
    }
}

#[test]
fn directinput_without_a_controller_answers_as_on_windows() {
    for ptr_size in [4, 8] {
        let mut p = Program::new(ptr_size);
        p.made("W 0800", 0x800, MODULE, IDIRECTINPUT8W);
        p.made("A 0800", 0x800, MODULE, IDIRECTINPUT8A);
        p.made("IUnknown 0800", 0x800, MODULE, IUNKNOWN);
        p.made("IDirectInput2W 0800", 0x800, MODULE, IDIRECTINPUT2W);
        p.made("no interface 0800", 0x800, MODULE, NOT_ONE);
        for (what, version) in [("W 0700", 0x700), ("W 0500", 0x500), ("W 0801", 0x801), ("W 0900", 0x900), ("W 0", 0)] {
            p.made(what, version, MODULE, IDIRECTINPUT8W);
        }
        p.made("W no module", 0x800, 0, IDIRECTINPUT8W);
        p.made("W wrong module", 0x800, 0x1234_0000, IDIRECTINPUT8W);
        let iid = p.guid(IDIRECTINPUT8W);
        let hr = p.call(CREATE, &[MODULE, 0x800, iid, 0, 0]);
        p.lines.push(format!("create NULL out: {hr:08x}"));

        let hr = p.create(0x800, MODULE, IDIRECTINPUT8W);
        p.lines.push(format!("create: {hr:08x}"));
        let di = p.out();
        for name in ["AddRef", "Release"] {
            let refs = p.method(di, name, &[]);
            p.lines.push(format!("{} {refs}", name.to_lowercase()));
        }
        p.asked(di, "IUnknown", IUNKNOWN);
        p.asked(di, "W", IDIRECTINPUT8W);
        p.asked(di, "A", IDIRECTINPUT8A);
        p.asked(di, "no interface", NOT_ONE);
        let iid = p.guid(IUNKNOWN);
        let hr = p.method(di, "QueryInterface", &[iid, 0]);
        p.lines.push(format!("query NULL out: {hr:08x}"));

        for kind in [1, 4, 5] {
            p.list(di, "class", kind, 0);
        }
        p.list(di, "class attached", 4, 1);
        p.list(di, "class attached feedback", 4, 0x101);
        p.list(di, "type", 0x15, 0);
        p.list(di, "type", 0x1D, 0);
        p.list(di, "bad flags", 4, 0x8000_0000);
        p.list(di, "bad flags", 4, 2);
        let hr = p.method(di, "EnumDevices", &[4, 0, 0, 0]);
        p.lines.push(format!("enum NULL callback: {hr:08x}"));

        p.device(di, "joystick", JOYSTICK);
        p.device(di, "unknown", NOT_ONE);
        let guid = p.guid(JOYSTICK);
        let hr = p.method(di, "CreateDevice", &[guid, 0, 0]);
        p.lines.push(format!("device NULL out: {hr:08x}"));
        let hr = p.method(di, "GetDeviceStatus", &[0]);
        p.lines.push(format!("device NULL guid: {hr:08x}"));
        let _ = p.m.write_u32(OUT as u32, 0xCCCC_CCCC);
        let hr = p.method(di, "FindDevice", &[guid, 0x9300, OUT]);
        let first = p.m.read_u32(OUT as u32).unwrap();
        p.lines.push(format!("find: {hr:08x} first {first:08x}"));
        for (what, module, version) in [("0800", MODULE, 0x800), ("0700", MODULE, 0x700), ("0900", MODULE, 0x900), ("no module", 0, 0x800)] {
            let hr = p.method(di, "Initialize", &[module, version]);
            p.lines.push(format!("initialize {what}: {hr:08x}"));
        }
        let hr = p.method(di, "RunControlPanel", &[0, 1]);
        p.lines.push(format!("panel bad flags: {hr:08x}"));
        let refs = p.method(di, "Release", &[]);
        p.lines.push(format!("last release {refs}"));

        let windows: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
        assert_eq!(p.lines, windows, "{ptr_size}-byte pointers");
        assert!(p.ctx.shared.borrow().ext.get::<State>().objects.is_empty());
    }
}

/// The mouse and the keyboard, which Windows lists and makes, are not made
/// here: the out is cleared, so a program does not call through it.
#[test]
fn the_system_mouse_and_keyboard_are_no_devices_yet() {
    let mut p = Program::new(8);
    p.create(0x800, MODULE, IDIRECTINPUT8A);
    let di = p.out();
    for (what, guid) in [("mouse", "6F1D2B60-D5A0-11CF-BFC7-444553540000"), ("keyboard", "6F1D2B61-D5A0-11CF-BFC7-444553540000")] {
        p.device(di, what, guid);
    }
    assert_eq!(p.lines, ["device mouse: 80040154 out null", "status mouse: 80040154", "device keyboard: 80040154 out null", "status keyboard: 80040154"]);
}

/// Both interfaces' method tables, and the arguments each method takes off
/// a 32-bit program's stack.
#[test]
fn the_methods_are_registered_with_their_arguments() {
    use crate::win32::dlls::Dll;
    for ptr_size in [4u32, 8] {
        let mut p = Program::new(ptr_size);
        for iid in [IDIRECTINPUT8W, IDIRECTINPUT8A] {
            p.create(0x800, MODULE, iid);
            let object = p.out() as u32;
            let table = p.m.read_ptr(object).unwrap() as u32;
            for (i, (name, _)) in METHODS.iter().enumerate() {
                assert_eq!(p.m.read_ptr(table + ptr_size * i as u32), Some(u64::from(p.ctx.builtin_proc(&entry_name(name)))), "{name}");
            }
        }
    }
    let mut entries = Vec::new();
    DLL.entry_points(&mut entries);
    assert_eq!(entries.len(), 11);
    let count = |dll: &str, name: &str| DLL.late32_arg_count(dll, &ImportName::ByName(name.into()));
    assert_eq!(count("DINPUT8.dll", CREATE), Some(Some(5)));
    assert_eq!(count("dinput.dll", CREATE), None);
    assert_eq!(count(FILE, "DI8_EnumDevices"), Some(Some(5)));
    assert_eq!(count(FILE, "DI8_EnumDevicesBySemantics"), Some(Some(6)));
    assert_eq!(count(FILE, "DI8_Nothing"), None);
}

/// A 64-bit program's interface identifier and out pointer above 4 GiB.
#[test]
fn pointers_above_4_gib_are_taken_whole() {
    let ctx = context(true);
    let mut m = High::new();
    let base = 0x8_0000_0000u64;
    let (module, iid, out) = (base, base + 0x100, base + 0x200);
    m.write_bytes_at(module, b"MZ").unwrap();
    m.write_bytes_at(iid, &guid_bytes(IDIRECTINPUT8W)).unwrap();
    assert_eq!(call(&ctx, &mut m, CREATE, &[module, 0x800, iid, out, 0]).unwrap().wide, Some(S_OK));
    let object = m.read_ptr_at(out).unwrap();
    assert_ne!(object, 0);
    m.write_ptr_at(out, NOWHERE).unwrap();
    assert_eq!(call(&ctx, &mut m, "DI8_QueryInterface", &[object, iid, out]).unwrap().wide, Some(S_OK));
    assert_eq!(m.read_ptr_at(out), Some(object));
    assert_eq!(call(&ctx, &mut m, "DI8_CreateDevice", &[object, iid, out, 0]).unwrap().wide, Some(REGDB_E_CLASSNOTREG));
    assert_eq!(m.read_ptr_at(out), Some(0));
}
