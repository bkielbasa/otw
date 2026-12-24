#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::super::{activation_factory, call as winrt_call, entry_names, guid_bytes, iid, Kind, IAGILEOBJECT, KEY_CREDENTIAL_MANAGER};
use super::*;
use crate::win32::nt6::testing::Sparse;

/// What a Windows runner answered (the `qt1916w` probe, x64).
const WINDOWS: &str = include_str!("../testdata/keycred-windows.txt");

/// The `name=value` field of the probe's line starting with `line`.
fn measured(line: &str, name: &str) -> String {
    let text = WINDOWS.lines().find(|l| l.split(' ').next() == Some(line)).unwrap_or_else(|| panic!("no {line} line"));
    let field = text.split(' ').find_map(|f| f.strip_prefix(name).and_then(|f| f.strip_prefix('='))).unwrap_or_else(|| panic!("no {name} in {text}"));
    field.to_owned()
}

fn hr(line: &str) -> u64 {
    u64::from_str_radix(&measured(line, "hr"), 16).unwrap()
}

/// A program whose handler's calls are noted.
struct Program {
    memory: Sparse,
    calls: Vec<(u64, Vec<u64>)>,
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
        self.calls.push((func, args.to_vec()));
        Some(0)
    }
}

const ADD_REF: u64 = 0x6000_0010;
const INVOKE: u64 = 0x6000_0030;
const HANDLER: u32 = 0x8000;

fn process(ptr_size: u32) -> (ApiContext, Program) {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().needs_nt = true;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = std::rc::Rc::new(procs);
    let mut m = Program { memory: Sparse::new(ptr_size), calls: Vec::new() };
    // The program's IAsyncOperationCompletedHandler<bool>: QueryInterface,
    // AddRef, Release, Invoke.
    let size = m.ptr_size();
    let vtable = HANDLER + 0x100;
    let _ = m.write_ptr(HANDLER, u64::from(vtable));
    for (i, f) in [0x6000_0000, ADD_REF, 0x6000_0020, INVOKE].into_iter().enumerate() {
        let _ = m.write_ptr(vtable + size * i as u32, f);
    }
    (ctx, m)
}

/// `method` of interface pointer `this`, as the program calls it.
fn method(ctx: &ApiContext, m: &mut Program, kind: &str, name: &str, args: &[u64]) -> u64 {
    winrt_call(ctx, m, &format!("WR_{kind}_{name}"), args).unwrap().wide.unwrap()
}

#[test]
fn the_interfaces_are_the_ones_windows_names() {
    let line = |name: &str| WINDOWS.lines().find(|l| l.starts_with(&format!("iid {name} "))).unwrap().rsplit(' ').next().unwrap();
    assert_eq!(line("IKeyCredentialManagerStatics"), STATICS_IID);
    assert_eq!(line("IAsyncOperation<bool>"), OPERATION_IID);
    assert_eq!(line("IAsyncInfo"), INFO_IID);
}

#[test]
fn windows_hello_is_said_not_to_be_there_through_a_completed_operation() {
    for ptr_size in [8, 4] {
        let (ctx, mut m) = process(ptr_size);
        let ptr = |m: &mut Program, at: u32| m.memory.read_ptr(at).unwrap();
        // RoGetActivationFactory(class, IKeyCredentialManagerStatics).
        let _ = m.write_bytes(0x1000, &guid_bytes(STATICS_IID));
        assert_eq!(activation_factory(&ctx, &mut m, KEY_CREDENTIAL_MANAGER, 0x1000, 0x1100), hr("factory-statics"));
        let statics = ptr(&mut m, 0x1100) as u32;
        assert_ne!(statics, 0);
        // The factory's IActivationFactory: no instances.
        let _ = m.write_bytes(0x1000, &guid_bytes("00000035-0000-0000-c000-000000000046"));
        assert_eq!(activation_factory(&ctx, &mut m, KEY_CREDENTIAL_MANAGER, 0x1000, 0x1100), hr("factory-activation"));
        let factory = ptr(&mut m, 0x1100);
        assert_eq!(method(&ctx, &mut m, "CredFactory", "ActivateInstance", &[factory, 0x1200]), hr("activate-instance"));
        assert_eq!(ptr(&mut m, 0x1200), 0);
        // IsSupportedAsync(&operation).
        assert_eq!(method(&ctx, &mut m, "CredStatics", "IsSupportedAsync", &[u64::from(statics), 0x1300]), hr("issupported"));
        let op = ptr(&mut m, 0x1300);
        assert_ne!(op, 0);
        // QueryInterface for IAsyncInfo and IAgileObject.
        let _ = m.write_bytes(0x1000, &guid_bytes(INFO_IID));
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "QueryInterface", &[op, 0x1000, 0x1400]), hr("qi-asyncinfo"));
        let info = ptr(&mut m, 0x1400);
        let _ = m.write_bytes(0x1000, &guid_bytes(IAGILEOBJECT));
        assert_eq!(method(&ctx, &mut m, "AsyncInfo", "QueryInterface", &[info, 0x1000, 0x1500]), hr("qi-agile"));
        assert_eq!(ptr(&mut m, 0x1500), op, "IAgileObject is the operation itself");
        // Started when handed out.
        assert_eq!(method(&ctx, &mut m, "AsyncInfo", "get_Status", &[info, 0x1600]), S_OK);
        assert_eq!(m.memory.read_u32(0x1600).unwrap().to_string(), measured("status-at-once=0", "status-at-once"));
        // put_Completed: the handler is held and called once, with the
        // operation and Completed.
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "put_Completed", &[op, u64::from(HANDLER)]), hr("put-completed"));
        let invokes: Vec<&Vec<u64>> = m.calls.iter().filter(|(f, _)| *f == INVOKE).map(|(_, a)| a).collect();
        assert_eq!(invokes.len().to_string(), measured("status=1", "handler-calls"));
        assert_eq!(invokes[0], &vec![u64::from(HANDLER), op, u64::from(COMPLETED)]);
        assert_eq!(invokes[0][2].to_string(), measured("status=1", "handler-status"));
        assert!(m.calls.iter().any(|(f, a)| *f == ADD_REF && a[0] == u64::from(HANDLER)));
        method(&ctx, &mut m, "AsyncInfo", "get_Status", &[info, 0x1600]);
        assert_eq!(m.memory.read_u32(0x1600).unwrap().to_string(), measured("status=1", "status"));
        // A second handler is refused.
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "put_Completed", &[op, u64::from(HANDLER)]), hr("put-completed-again"));
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "get_Completed", &[op, 0x1700]), hr("get-completed"));
        // The result: false.
        let _ = m.write_bytes(0x1800, &[0xCC]);
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "GetResults", &[op, 0x1800]), hr("results"));
        assert_eq!(m.read_bytes(0x1800, 1).unwrap()[0].to_string(), measured("results", "value"));
        assert_eq!(method(&ctx, &mut m, "AsyncInfo", "get_ErrorCode", &[info, 0x1900]), S_OK);
        assert_eq!(format!("{:08x}", m.memory.read_u32(0x1900).unwrap()), measured("errorcode=00000000", "errorcode"));
        assert_eq!(method(&ctx, &mut m, "AsyncInfo", "get_Id", &[info, 0x1a00]), S_OK);
        assert_ne!(m.memory.read_u32(0x1a00).unwrap(), 0);
        // Its class and trust.
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "GetRuntimeClassName", &[op, 0x1b00]), hr("class"));
        let name = ptr(&mut m, 0x1b00) as u32;
        assert_eq!(crate::win32::nt::hstring_text(&mut m, name), measured("class", "name"));
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "GetTrustLevel", &[op, 0x1c00]), S_OK);
        assert_eq!(m.memory.read_u32(0x1c00).unwrap().to_string(), measured("trust=0", "trust"));
        // Closed, it has no results.
        assert_eq!(method(&ctx, &mut m, "AsyncInfo", "Close", &[info]), hr("close"));
        assert_eq!(method(&ctx, &mut m, "AsyncBool", "GetResults", &[op, 0x1800]), hr("results-after-close"));
    }
}

#[test]
fn an_operation_not_yet_looked_at_has_no_results() {
    let (ctx, mut m) = process(8);
    let _ = m.write_bytes(0x1000, &guid_bytes(STATICS_IID));
    activation_factory(&ctx, &mut m, KEY_CREDENTIAL_MANAGER, 0x1000, 0x1100);
    let statics = m.memory.read_ptr(0x1100).unwrap();
    method(&ctx, &mut m, "CredStatics", "IsSupportedAsync", &[statics, 0x1300]);
    let op = m.memory.read_ptr(0x1300).unwrap();
    assert_eq!(method(&ctx, &mut m, "AsyncBool", "GetResults", &[op, 0x1800]), E_ILLEGAL_METHOD_CALL);
    // An IID the class does not have.
    let _ = m.write_bytes(0x1000, &guid_bytes(iid(Kind::Settings)));
    assert_eq!(activation_factory(&ctx, &mut m, KEY_CREDENTIAL_MANAGER, 0x1000, 0x1100), 0x8000_4002);
}

#[test]
fn a_32_bit_caller_pops_each_methods_own_arguments() {
    for (name, count) in [
        ("WR_CredStatics_IsSupportedAsync", 2),
        ("WR_CredStatics_RequestCreateAsync", 4),
        ("WR_CredStatics_OpenAsync", 3),
        ("WR_AsyncBool_put_Completed", 2),
        ("WR_AsyncBool_GetResults", 2),
        ("WR_AsyncInfo_get_Status", 2),
        ("WR_AsyncInfo_Close", 1),
        ("WR_AsyncInfo_Cancel", 1),
    ] {
        assert_eq!(crate::win32::winrt::arg_count32(name), Some(count), "{name}");
    }
}
