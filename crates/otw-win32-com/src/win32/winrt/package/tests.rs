//! The package's classes against what Windows answered `appdata2738.cpp`
//! (`../testdata/appdata2738-windows.txt`): each kept line asked again, as
//! a 64-bit and as a 32-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::super::{call as winrt_call, entry_names};
use super::*;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::GuestMemoryAt;

const WINDOWS: &str = include_str!("../testdata/appdata2738-windows.txt");

const IID: u32 = 0x5000;
const OUT: u32 = 0x5100;
const CLASS: u32 = 0x5200;
const NAME: u32 = 0x5300;

fn context(x64: bool) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().needs_nt = true;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = std::rc::Rc::new(procs);
    ctx
}

fn iid_of(name: &str) -> &'static str {
    match name {
        "IUnknown" => IUNKNOWN,
        "IInspectable" => IINSPECTABLE,
        "IActivationFactory" => iid(Kind::AppDataFactory),
        "IAgileObject" => IAGILEOBJECT,
        "IWeakReferenceSource" => "00000038-0000-0000-c000-000000000046",
        "IPersist" => "0000010c-0000-0000-c000-000000000046",
        "IApplicationDataStatics" => APPLICATION_DATA_IID,
        "IPackageStatics" => PACKAGE_IID,
        "IAppInfoStatics" => APP_INFO_IID,
        _ => panic!("{name}"),
    }
}

/// A program asking for one class.
struct Program {
    ctx: ApiContext,
    m: Sparse,
    class: String,
}

impl Program {
    fn pointer(&mut self) -> (u64, &'static str) {
        let out = self.m.read_ptr(OUT).unwrap();
        (out, match out {
            0 => "null",
            0x77 => "unwritten",
            _ => "some",
        })
    }

    /// RoGetActivationFactory for `iid`: the HRESULT and the pointer.
    fn factory(&mut self, iid: &str) -> (u64, u64, &'static str) {
        let units: Vec<u8> = self.class.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let length = self.class.len() as u64;
        self.m.write_bytes(NAME, &units).unwrap();
        crate::win32::nt::call(&self.ctx, &mut self.m, "WindowsCreateString", &[NAME.into(), length, CLASS.into()]).unwrap();
        let class = self.m.read_ptr(CLASS).unwrap();
        self.m.write_bytes(IID, &guid_bytes(iid)).unwrap();
        self.m.write_ptr(OUT, 0x77).unwrap();
        let text = crate::win32::nt::hstring_text(&mut self.m, class);
        let hr = super::super::activation_factory(&self.ctx, &mut self.m, &text, IID, OUT);
        let (at, shape) = self.pointer();
        (hr, at, shape)
    }

    /// The method in `slot` of an interface pointer, found through its
    /// vtable as the program finds it.
    fn method(&mut self, object: u64, slot: u32, args: &[u64]) -> u64 {
        let size = self.m.ptr_size();
        let table = self.m.read_ptr(object as u32).unwrap() as u32;
        let entry = self.m.read_ptr(table + slot * size).unwrap() as u32;
        let name = self.ctx.builtin.iter().find(|(_, &at)| at == entry).map(|(name, _)| name.clone()).expect("a vtable entry");
        let mut all = vec![object];
        all.extend(args);
        self.m.write_ptr(OUT, 0x77).unwrap();
        let outcome = winrt_call(&self.ctx, &mut self.m, &name, &all).unwrap();
        if size == 4 {
            assert_eq!(outcome.arg_count, all.len(), "{name}'s stack arguments");
        }
        outcome.wide.unwrap()
    }

    /// The kept line `line` as OTW answers it.
    fn answer(&mut self, line: &str) -> String {
        let words: Vec<&str> = line.split(' ').collect();
        let object = |p: &mut Self, name: &str| p.factory(iid_of(if name == "factory" { "IActivationFactory" } else { name })).1;
        let out = u64::from(OUT);
        match words.as_slice() {
            ["factory", "=", ..] => {
                let (hr, _, shape) = self.factory(iid_of("IActivationFactory"));
                format!("factory = {hr:08x} {shape}")
            }
            ["factory", name, "=", ..] if name.starts_with('I') => {
                let (hr, _, shape) = self.factory(iid_of(name));
                format!("factory {name} = {hr:08x} {shape}")
            }
            [of, "again", ..] => {
                let statics = object(self, of);
                let again = object(self, of);
                let generic = object(self, "factory");
                let mut identity = |object| {
                    self.m.write_bytes(IID, &guid_bytes(IUNKNOWN)).unwrap();
                    self.method(object, 0, &[IID.into(), OUT.into()]);
                    self.pointer().0
                };
                let same = |same: bool| if same { "same" } else { "another" };
                format!("{of} again {} identity {}", same(statics == again), same(identity(statics) == identity(generic)))
            }
            [of, "query", name, ..] => {
                let object = object(self, of);
                self.m.write_bytes(IID, &guid_bytes(iid_of(name))).unwrap();
                let hr = self.method(object, 0, &[IID.into(), out]);
                format!("{of} query {name} = {hr:08x} {}", self.pointer().1)
            }
            [of, "name", ..] => {
                let object = object(self, of);
                let hr = self.method(object, 4, &[out]);
                format!("{of} name = {hr:08x} {}", self.pointer().1)
            }
            [of, "trust", ..] => {
                let object = object(self, of);
                let hr = self.method(object, 5, &[out]);
                format!("{of} trust = {hr:08x} {:x}", self.m.read_u32(OUT).unwrap())
            }
            ["ActivateInstance", ..] => {
                let object = object(self, "factory");
                let hr = self.method(object, 6, &[out]);
                format!("ActivateInstance = {hr:08x} {}", self.pointer().1)
            }
            [name @ ("get_Current" | "get_Current(NULL)"), ..] => {
                let statics = match self.class.rsplit('.').next().unwrap() {
                    "ApplicationData" => "IApplicationDataStatics",
                    "Package" => "IPackageStatics",
                    _ => "IAppInfoStatics",
                };
                let object = object(self, statics);
                if name.ends_with("(NULL)") {
                    return format!("{name} = {:08x}", self.method(object, 6, &[0]));
                }
                let hr = self.method(object, 6, &[out]);
                format!("{name} = {hr:08x} {}", self.pointer().1)
            }
            _ => panic!("{line}"),
        }
    }
}

#[test]
fn a_program_with_no_package_gets_windows_answers_from_the_classes() {
    for size in [8, 4] {
        let mut program = Program { ctx: context(size == 8), m: Sparse::new(size), class: String::new() };
        let mut checked = 0;
        for line in WINDOWS.lines() {
            if let Some(class) = line.strip_prefix("# ") {
                program.class = class.to_owned();
                continue;
            }
            assert_eq!(program.answer(line), line, "{} ({size}-byte pointers)", program.class);
            checked += 1;
        }
        assert_eq!(checked, 69);
    }
}

#[test]
fn the_packages_classes_are_served_and_their_neighbours_are_not() {
    for name in ["Windows.Storage.ApplicationData", "Windows.ApplicationModel.Package", "Windows.ApplicationModel.AppInfo"] {
        assert!(super::super::is_class(name), "{name}");
    }
    // (AppInstance's other methods are not measured.)
    assert!(!super::super::is_class("Windows.ApplicationModel.AppInstance"));
    assert!(!super::super::is_class("Windows.Storage.ApplicationDataManager"));
}

#[test]
fn an_out_whose_low_half_is_0_is_no_null() {
    let ctx = context(true);
    let mut m = High::new();
    let statics = factory(&ctx, &mut m, "Windows.Storage.ApplicationData", &guid_bytes(APPLICATION_DATA_IID)).unwrap();
    let out = 0x8_0000_0000;
    m.write_u64_at(out, u64::MAX).unwrap();
    let got = winrt_call(&ctx, &mut m, "WR_AppDataStatics_get_Current", &[statics.into(), out]).unwrap();
    assert_eq!((got.wide, m.read_u64_at(out)), (Some(NO_PACKAGE), Some(0)));
}
