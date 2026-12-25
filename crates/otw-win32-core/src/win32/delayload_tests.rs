//! ResolveDelayLoadedAPI and its kin (#2128) with OTW's own made-up images
//! only: a parent image laid out in memory with a delay-load descriptor,
//! and made-up DLLs on the test's drive C:. What each pins was measured on
//! Windows (`scripts/windows-oracle/dl2128.c`, notes `dl2128.md`).

use super::*;
use crate::{
    kernel::{
        pe::testing::pe,
        syscall::{Args, SystemCalls},
    },
    win32::crt::TestDir,
};
use ::std::collections::BTreeMap;

/// A process's memory with room everywhere, above 4 GiB too, whose guest
/// calls (the failure hooks) are recorded: (function, arguments, the
/// DELAYLOAD_INFO the second argument points at), each answered from
/// `answers`.
struct Space {
    bytes: BTreeMap<u64, u8>,
    ptr: u32,
    answers: BTreeMap<u64, u64>,
    calls: Vec<(u64, Vec<u64>, Vec<u8>)>,
}

impl Space {
    fn new(x64: bool) -> Self {
        Self { bytes: BTreeMap::new(), ptr: if x64 { 8 } else { 4 }, answers: BTreeMap::new(), calls: Vec::new() }
    }
}

impl GuestMemory for Space {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        self.ptr
    }
    fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
        Some(preferred)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let info = match args.get(1) {
            Some(&at) if args.first() == Some(&4) => self.read_bytes_at(at, if self.ptr == 8 { 72 } else { 36 }).unwrap(),
            _ => Vec::new(),
        };
        self.calls.push((func, args.to_vec(), info));
        Some(self.answers.get(&func).copied().unwrap_or(0))
    }
}

/// An import of the made-up parent.
#[derive(Clone, Copy)]
enum Wanted {
    Name(&'static str),
    Ordinal(u16),
}

/// The parent image laid out at `base`: headers (SizeOfImage 0x4000, a
/// delay-load directory), one descriptor for `dll` with a slot per
/// import, each slot holding an address in the image (the load thunk).
struct Parent {
    base: u64,
    descriptor: u64,
    dll_at: u64,
    handle_at: u64,
    iat: u64,
    names: Vec<u64>,
    width: u64,
}

const LOAD_THUNK: u64 = 0x2000;

impl Parent {
    fn new(m: &mut Space, base: u64, dll: &str, imports: &[Wanted]) -> Self {
        let x64 = m.ptr == 8;
        let width = u64::from(m.ptr);
        let put32 = |m: &mut Space, at: u64, value: u32| m.write_bytes_at(at, &value.to_le_bytes()).unwrap();
        m.write_bytes_at(base, b"MZ").unwrap();
        put32(m, base + 0x3C, 0x80);
        m.write_bytes_at(base + 0x80, b"PE\0\0").unwrap();
        m.write_bytes_at(base + 0x80 + 24, if x64 { &[0x0B, 0x02] } else { &[0x0B, 0x01] }).unwrap();
        put32(m, base + 0x80 + 24 + 56, 0x4000);
        put32(m, base + 0x80 + 24 + if x64 { 112 } else { 96 } + 13 * 8, 0x1000);
        let (descriptor, dll_at, handle_at, iat, int) = (base + 0x1000, base + 0x1100, base + 0x1200, base + 0x1300, base + 0x1400);
        for (i, value) in [1u32, 0x1100, 0x1200, 0x1300, 0x1400, 0, 0, 0].into_iter().enumerate() {
            put32(m, descriptor + 4 * i as u64, value);
        }
        m.write_bytes_at(dll_at, format!("{dll}\0").as_bytes()).unwrap();
        let mut names = Vec::new();
        let mut hint = base + 0x1500;
        for (i, import) in imports.iter().enumerate() {
            let entry = match *import {
                Wanted::Ordinal(n) => (1u64 << (width * 8 - 1)) | u64::from(n),
                Wanted::Name(name) => {
                    m.write_bytes_at(hint, format!("\0\0{name}\0").as_bytes()).unwrap();
                    names.push(hint + 2);
                    let rva = hint - base;
                    hint += 0x40;
                    rva
                }
            };
            m.write_ptr_at(int + width * i as u64, entry).unwrap();
            m.write_ptr_at(iat + width * i as u64, base + LOAD_THUNK).unwrap();
        }
        Parent { base, descriptor, dll_at, handle_at, iat, names, width }
    }

    fn slot(&self, i: u64) -> u64 {
        self.iat + self.width * i
    }

    fn call(&self, i: u64, dll_hook: u64, system_hook: u64) -> Resolve {
        Resolve { base: self.base, descriptor: self.descriptor, dll_hook, system_hook, thunk: self.slot(i), flags: 0 }
    }
}

/// A made-up DLL linked at `base`.
fn dll_at(x64: bool, exports: &[&str], base: u32) -> Vec<u8> {
    let mut file = pe(x64, true, &[], exports);
    if x64 {
        file[0x58 + 24..0x58 + 32].copy_from_slice(&u64::from(base).to_le_bytes());
    } else {
        file[0x58 + 28..0x58 + 32].copy_from_slice(&base.to_le_bytes());
    }
    file
}

const DELAY_BASE: u32 = 0x1200_0000;
const FORWARD_BASE: u32 = 0x1300_0000;
const THUNKS: u32 = 0x0F00_0000;
const DLL_HOOK: u64 = 0x50_1000;
const SYSTEM_HOOK: u64 = 0x50_2000;

/// A process of the width with the made-up DLLs in its program's folder:
/// delay2128.dll (alpha = ordinal 1, beta = 2) and fwd2128.dll (Moved,
/// forwarded to delay2128.alpha).
fn process(tag: &str, x64: bool) -> (ApiContext, Space) {
    let root = TestDir::drive(tag).kept();
    std::fs::create_dir_all(root.join("APP")).unwrap();
    std::fs::write(root.join("APP/delay2128.dll"), dll_at(x64, &["alpha", "beta"], DELAY_BASE)).unwrap();
    std::fs::write(root.join("APP/fwd2128.dll"), dll_at(x64, &["Moved=delay2128.alpha"], FORWARD_BASE)).unwrap();
    let mut ctx = ApiContext::default();
    // The subsystem's functions are thunks there.
    ctx.builtin = ::std::rc::Rc::new(::std::collections::HashMap::from([("__dynamic_base".to_string(), THUNKS)]));
    ctx.shared.borrow_mut().program_path = b"C:\\APP\\APP.EXE".to_vec();
    ctx.shared.borrow_mut().current_dir = b"C:\\APP".to_vec();
    ctx.shared.borrow_mut().x64 = x64;
    (ctx, Space::new(x64))
}

#[test]
fn a_slot_is_bound_by_name_and_by_ordinal_and_the_dlls_handle_kept() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(&format!("delayload-bind-{x64}"), x64);
        let parent = Parent::new(&mut m, 0x40_0000, "delay2128.dll", &[Wanted::Name("beta"), Wanted::Ordinal(1), Wanted::Name("beta")]);
        let function = u64::from(DELAY_BASE) + 0x1000;
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, DLL_HOOK, SYSTEM_HOOK)), function, "x64 {x64}");
        assert_eq!(m.read_ptr_at(parent.handle_at), Some(u64::from(DELAY_BASE)), "the module handle stored");
        assert_eq!(m.read_ptr_at(parent.slot(0)), Some(function), "the slot written");
        assert_eq!(m.read_ptr_at(parent.slot(2)), Some(parent.base + LOAD_THUNK), "only that slot");
        // The handle there: the second import is by ordinal, of the same DLL.
        assert_eq!(resolve(&ctx, &mut m, &parent.call(1, 0, 0)), function);
        assert_eq!(m.read_ptr_at(parent.slot(1)), Some(function));
        assert!(m.calls.is_empty(), "no hook called");
        assert_eq!(ctx.shared.borrow().last_error, 0, "the last error left alone");
    }
}

#[test]
fn a_forwarder_and_an_api_set_name_are_followed() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(&format!("delayload-forward-{x64}"), x64);
        let parent = Parent::new(&mut m, 0x40_0000, "FWD2128.DLL", &[Wanted::Name("Moved")]);
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, 0, 0)), u64::from(DELAY_BASE) + 0x1000, "delay2128's alpha");
        assert_eq!(m.read_ptr_at(parent.handle_at), Some(u64::from(FORWARD_BASE)), "the handle is the forwarding DLL's");

        // A DLL of the subsystem's own through its API set name.
        let parent = Parent::new(&mut m, 0x60_0000, "api-ms-win-core-synch-l1-2-0.dll", &[Wanted::Name("Sleep")]);
        let sleep = resolve(&ctx, &mut m, &parent.call(0, 0, 0));
        assert_ne!(sleep, 0);
        assert_eq!(m.read_ptr_at(parent.slot(0)), Some(sleep));
        let kernelbase = crate::win32::kernel32::process_module_handle(&ctx, "KERNELBASE.dll").unwrap();
        assert_eq!(m.read_ptr_at(parent.handle_at), Some(u64::from(kernelbase)));
    }
}

#[test]
fn a_missing_dll_calls_the_dll_hook_with_reason_4_and_what_failed() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(&format!("delayload-nodll-{x64}"), x64);
        m.answers.insert(DLL_HOOK, 0x2128D);
        m.answers.insert(SYSTEM_HOOK, 0x2128E);
        let parent = Parent::new(&mut m, 0x40_0000, "nosuch2128.dll", &[Wanted::Name("Foo2128")]);
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, DLL_HOOK, SYSTEM_HOOK)), 0x2128D, "the hook's answer");
        let (func, args, info) = m.calls.remove(0);
        assert!(m.calls.is_empty(), "the system hook not called");
        assert_eq!(func, DLL_HOOK);
        assert_eq!(args[0], 4);
        let expected = Failure {
            descriptor: parent.descriptor,
            thunk: parent.slot(0),
            dll_at: parent.dll_at,
            by_ordinal: false,
            description: parent.names[0],
            module: 0,
            error: 126,
        };
        assert_eq!(info, info_bytes(&expected, x64));
        assert_eq!(m.read_ptr_at(parent.slot(0)), Some(parent.base + LOAD_THUNK), "the slot keeps its value");
        assert_eq!(m.read_ptr_at(parent.handle_at), Some(0));

        // No DLL hook: the system hook, with the image's names.
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, 0, SYSTEM_HOOK)), 0x2128E);
        assert_eq!(m.calls.remove(0).1, [parent.dll_at, parent.names[0]]);
        // The DLL hook gives NULL: the system hook too.
        m.answers.insert(DLL_HOOK, 0);
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, DLL_HOOK, SYSTEM_HOOK)), 0x2128E);
        assert_eq!(m.calls.iter().map(|c| c.0).collect::<Vec<_>>(), [DLL_HOOK, SYSTEM_HOOK]);
        m.calls.clear();
        // Neither: NULL.
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, 0, 0)), 0);
        assert_eq!(m.read_ptr_at(parent.slot(0)), Some(parent.base + LOAD_THUNK));
        assert_eq!(ctx.shared.borrow().last_error, 0, "the last error left alone");
    }
}

#[test]
fn a_missing_function_is_127_and_a_missing_ordinal_182_whose_answer_fills_the_slot() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(&format!("delayload-nofunc-{x64}"), x64);
        m.answers.insert(DLL_HOOK, 0x2128D);
        m.answers.insert(SYSTEM_HOOK, 0x2128E);
        let parent = Parent::new(&mut m, 0x40_0000, "delay2128.dll", &[Wanted::Name("Foo2128"), Wanted::Ordinal(999)]);
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, DLL_HOOK, SYSTEM_HOOK)), 0x2128D);
        let info = m.calls.remove(0).2;
        let mut expected = Failure {
            descriptor: parent.descriptor,
            thunk: parent.slot(0),
            dll_at: parent.dll_at,
            by_ordinal: false,
            description: parent.names[0],
            module: u64::from(DELAY_BASE),
            error: 127,
        };
        assert_eq!(info, info_bytes(&expected, x64), "the module handle and ERROR_PROC_NOT_FOUND");
        assert_eq!(m.read_ptr_at(parent.slot(0)), Some(parent.base + LOAD_THUNK), "a name's slot keeps its value");

        assert_eq!(resolve(&ctx, &mut m, &parent.call(1, DLL_HOOK, SYSTEM_HOOK)), 0x2128D);
        expected.thunk = parent.slot(1);
        expected.by_ordinal = true;
        expected.description = 999;
        expected.error = 182;
        assert_eq!(m.calls.remove(0).2, info_bytes(&expected, x64), "ERROR_INVALID_ORDINAL");
        assert_eq!(m.read_ptr_at(parent.slot(1)), Some(0x2128D), "an ordinal's slot takes the answer");
        // The system hook is given the ordinal.
        m.write_ptr_at(parent.slot(1), parent.base + LOAD_THUNK).unwrap();
        assert_eq!(resolve(&ctx, &mut m, &parent.call(1, 0, SYSTEM_HOOK)), 0x2128E);
        assert_eq!(m.calls.remove(0).1, [parent.dll_at, 999]);
        assert_eq!(m.read_ptr_at(parent.slot(1)), Some(0x2128E));
    }
}

#[test]
fn flags_a_descriptor_of_addresses_and_a_bound_slot_do_nothing() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(&format!("delayload-nothing-{x64}"), x64);
        let parent = Parent::new(&mut m, 0x40_0000, "delay2128.dll", &[Wanted::Name("alpha")]);
        let mut flagged = parent.call(0, DLL_HOOK, SYSTEM_HOOK);
        flagged.flags = 1;
        assert_eq!(resolve(&ctx, &mut m, &flagged), 0);
        // A slot holding an address outside the image: given back as it is.
        m.write_ptr_at(parent.slot(0), 0x2128A).unwrap();
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, DLL_HOOK, SYSTEM_HOOK)), 0x2128A);
        // Attributes without the RVA bit.
        m.write_ptr_at(parent.slot(0), parent.base + LOAD_THUNK).unwrap();
        m.write_bytes_at(parent.descriptor, &0u32.to_le_bytes()).unwrap();
        assert_eq!(resolve(&ctx, &mut m, &parent.call(0, DLL_HOOK, SYSTEM_HOOK)), 0);
        assert!(m.calls.is_empty(), "no hook");
        assert_eq!(m.read_ptr_at(parent.handle_at), Some(0), "nothing loaded");
        assert!(ctx.modules.borrow().is_empty());
        // A handle there already: the DLL's name is not looked at.
        m.write_bytes_at(parent.descriptor, &1u32.to_le_bytes()).unwrap();
        let other = Parent::new(&mut m, 0x60_0000, "nosuch2128.dll", &[Wanted::Name("Sleep")]);
        let kernel32 = crate::win32::kernel32::process_module_handle(&ctx, "KERNEL32.dll").unwrap();
        m.write_ptr_at(other.handle_at, u64::from(kernel32)).unwrap();
        assert_ne!(resolve(&ctx, &mut m, &other.call(0, DLL_HOOK, SYSTEM_HOOK)), 0);
        assert!(m.calls.is_empty());
    }
}

/// A 64-bit program above 4 GiB: its image, its hooks and what they are
/// told are taken whole.
#[test]
fn a_64_bit_programs_pointers_above_4_gib_are_taken_whole() {
    let (ctx, mut m) = process("delayload-high", true);
    let (dll_hook, system_hook) = (0x7FF6_0000_1000u64, 0x7FF6_0000_2000u64);
    m.answers.insert(dll_hook, 0x7FF6_0000_3000);
    let parent = Parent::new(&mut m, 0x1_4000_0000, "delay2128.dll", &[Wanted::Name("beta"), Wanted::Name("Foo2128")]);
    assert_eq!(resolve(&ctx, &mut m, &parent.call(0, dll_hook, system_hook)), u64::from(DELAY_BASE) + 0x1000);
    assert_eq!(m.read_ptr_at(parent.handle_at), Some(u64::from(DELAY_BASE)));
    assert_eq!(m.read_ptr_at(parent.slot(0)), Some(u64::from(DELAY_BASE) + 0x1000));
    // Nothing at the low halves.
    assert_eq!(m.read_ptr_at(parent.handle_at as u32 as u64), Some(0));
    assert_eq!(resolve(&ctx, &mut m, &parent.call(1, dll_hook, system_hook)), 0x7FF6_0000_3000, "the hook's answer whole");
    let (func, _, info) = m.calls.remove(0);
    assert_eq!(func, dll_hook);
    let expected = Failure {
        descriptor: parent.descriptor,
        thunk: parent.slot(1),
        dll_at: parent.dll_at,
        by_ordinal: false,
        description: parent.names[1],
        module: u64::from(DELAY_BASE),
        error: 127,
    };
    assert_eq!(info, info_bytes(&expected, true));
    // Through the call, as a program makes it.
    m.answers.insert(system_hook, 0x7FF6_0000_4000);
    let args = [parent.base, parent.descriptor, 0, system_hook, parent.slot(1), 0];
    let outcome = SystemCalls::call(&ctx, &mut m, "KERNELBASE.dll", &ImportName::ByName("ResolveDelayLoadedAPI".into()), &Args::new(args.to_vec(), true), 0).unwrap();
    assert_eq!(outcome.wide, Some(0x7FF6_0000_4000));
    assert_eq!(m.calls.remove(0).1, [parent.dll_at, parent.names[1]]);
}

#[test]
fn the_delayload_info_is_36_bytes_in_a_32_bit_process_and_72_in_a_64_bit_one() {
    let what = Failure { descriptor: 0x11, thunk: 0x22, dll_at: 0x33, by_ordinal: true, description: 7, module: 0x44, error: 182 };
    let x86 = info_bytes(&what, false);
    let dword = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    assert_eq!(x86.len(), 36);
    assert_eq!([0, 4, 8, 12, 16, 20, 24, 28, 32].map(|at| dword(&x86, at)), [36, 0x11, 0x22, 0x33, 0, 7, 0x44, 0, 182]);
    let x64 = info_bytes(&what, true);
    let qword = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    assert_eq!(x64.len(), 72);
    assert_eq!(dword(&x64, 0), 72);
    assert_eq!([8, 16, 24, 40, 48, 56].map(|at| qword(&x64, at)), [0x11, 0x22, 0x33, 7, 0x44, 0]);
    assert_eq!((dword(&x64, 32), dword(&x64, 64)), (0, 182));
    assert_eq!(dword(&info_bytes(&Failure { by_ordinal: false, ..what }, true), 32), 1, "ImportDescribedByName");
}

#[test]
fn query_optional_answers_for_a_declared_import_that_is_there() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(&format!("delayload-query-{x64}"), x64);
        let parent = Parent::new(&mut m, 0x40_0000, "delay2128.dll", &[Wanted::Name("alpha"), Wanted::Name("Gone2128"), Wanted::Ordinal(2)]);
        let text = |m: &mut Space, at: u64, s: &str| {
            m.write_bytes_at(at, format!("{s}\0").as_bytes()).unwrap();
            at
        };
        let (dll, upper) = (text(&mut m, 0x70_0000, "delay2128.dll"), text(&mut m, 0x70_0100, "DELAY2128.DLL"));
        let (alpha, gone, other) = (text(&mut m, 0x70_0200, "alpha"), text(&mut m, 0x70_0300, "Gone2128"), text(&mut m, 0x70_0400, "beta"));
        let ask = |m: &mut Space, d: u64, f: u64, reserved: u64| query_optional(&ctx, m, parent.base, d, f, reserved);
        assert_eq!(ask(&mut m, dll, alpha, 0), (true, None));
        assert_eq!(ask(&mut m, upper, alpha, 0), (true, None), "the DLL's name in any case");
        assert_eq!(ask(&mut m, dll, 2, 0), (true, None), "by ordinal");
        assert_eq!(ask(&mut m, dll, other, 0), (false, Some(126)), "not declared");
        assert_eq!(ask(&mut m, dll, gone, 0), (false, Some(126)), "declared, not in the DLL");
        assert_eq!(ask(&mut m, dll, alpha, 1), (false, None), "reserved");
        // A module without a delay-load directory.
        m.write_bytes_at(parent.base + 0x80 + 24 + if x64 { 112 } else { 96 } + 13 * 8, &[0; 4]).unwrap();
        assert_eq!(ask(&mut m, dll, alpha, 0), (false, None));
    }
}

#[test]
fn the_functions_are_kernelbases_kernel32s_ntdlls_and_their_api_sets() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(&format!("delayload-names-{x64}"), x64);
        for (dll, name) in [
            ("KERNEL32.dll", "ResolveDelayLoadedAPI"),
            ("KERNELBASE.dll", "ResolveDelayLoadedAPI"),
            ("api-ms-win-core-delayload-l1-1-0.dll", "ResolveDelayLoadedAPI"),
            ("api-ms-win-core-delayload-l1-1-1.dll", "ResolveDelayLoadedAPI"),
            ("ntdll.dll", "LdrResolveDelayLoadedAPI"),
        ] {
            let parent = Parent::new(&mut m, 0x40_0000, "delay2128.dll", &[Wanted::Name("beta")]);
            m.write_ptr_at(parent.handle_at, 0).unwrap();
            let args = vec![parent.base, parent.descriptor, 0, 0, parent.slot(0), 0];
            let outcome = SystemCalls::call(&ctx, &mut m, dll, &ImportName::ByName(name.into()), &Args::new(args, x64), 0);
            let outcome = outcome.unwrap_or_else(|| panic!("{dll}!{name} not handled"));
            assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), u64::from(DELAY_BASE) + 0x1000, "{dll}!{name}");
            if !x64 {
                assert_eq!(outcome.arg_count, 6, "{dll}!{name}: stdcall");
            }
        }
    }
    // Windows' KERNEL32 has no QueryOptionalDelayLoadedAPI (KERNELBASE does).
    assert!(!crate::win32::kernel32::exports("KERNEL32.dll", "QueryOptionalDelayLoadedAPI"));
    assert!(crate::win32::kernel32::exports("KERNELBASE.dll", "QueryOptionalDelayLoadedAPI"));
}

#[test]
fn the_failure_hook_ends_the_process_with_1285() {
    let (ctx, mut m) = process("delayload-hook", false);
    m.write_bytes_at(0x70_0000, b"nosuch2128.dll\0").unwrap();
    let outcome = call(&ctx, &mut m, "DelayLoadFailureHook", &[0x70_0000, 7]).unwrap();
    assert_eq!(outcome.exit_code, Some(1285));
    assert_eq!(outcome.arg_count, 2);
}
