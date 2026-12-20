//! Tests of OutputDebugString's exception and the vectored handler lists.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

/// Memory anywhere, and what each vectored handler call saw.
#[derive(Default)]
struct Handlers {
    bytes: std::collections::BTreeMap<u32, u8>,
    wide: bool,
    /// (handler, code, ExceptionInformation, the strings it points at)
    seen: Vec<(u32, u32, Vec<u64>, Vec<String>)>,
    /// What the handlers return, in turn (then 0, CONTINUE_SEARCH).
    verdicts: Vec<u64>,
    /// (ExceptionAddress, the context's instruction pointer) each saw.
    places: Vec<(u64, u64)>,
}

impl GuestMemory for Handlers {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        // EXCEPTION_POINTERS -> EXCEPTION_RECORD: the code, the count
        // and ExceptionInformation, in the process's pointer size.
        let pointers = args[0] as u32;
        let (record, count_at, info_at, size) = if self.wide {
            (self.read_u64(pointers).unwrap() as u32, 0x18, 0x20, 8)
        } else {
            (self.read_u32(pointers).unwrap(), 16, 20, 4)
        };
        let code = self.read_u32(record).unwrap();
        let count = self.read_u32(record + count_at).unwrap();
        let place = if self.wide {
            let context = self.read_u64(pointers + 8).unwrap() as u32;
            (self.read_u64(record + 0x10).unwrap(), self.read_u64(context + 0xF8).unwrap())
        } else {
            let context = self.read_u32(pointers + 4).unwrap();
            (self.read_u32(record + 12).unwrap() as u64, self.read_u32(context + crate::kernel::eh::CTX_EIP).unwrap() as u64)
        };
        self.places.push(place);
        let info: Vec<u64> = (0..count)
            .map(|i| {
                let at = record + info_at + i * size;
                if size == 8 { self.read_u64(at).unwrap() } else { self.read_u32(at).unwrap() as u64 }
            })
            .collect();
        let mut strings = Vec::new();
        for (index, &pointer) in info.iter().enumerate().filter(|(index, _)| index % 2 == 1) {
            let wide = code == super::DBG_PRINTEXCEPTION_WIDE_C && index == 1;
            strings.push(if wide {
                String::from_utf16_lossy(&crate::win32::unicode::read_wstr(self, pointer as u32))
            } else {
                String::from_utf8_lossy(&crate::kernel::memory::read_cstr(self, pointer as u32)).into_owned()
            });
        }
        self.seen.push((func, code, info, strings));
        Some(if self.verdicts.is_empty() { 0 } else { self.verdicts.remove(0) })
    }
}

const HELLO: u32 = 0x9000;
const HELLO_W: u32 = 0x9100;
const CONTINUE_EXECUTION: u64 = 0xFFFF_FFFF;

fn handlers(wide: bool) -> (crate::win32::ApiContext, Handlers) {
    let mut memory = Handlers { wide, ..Default::default() };
    memory.write_bytes(HELLO, b"Hello World\0").unwrap();
    let units: Vec<u8> = "Hello World\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    memory.write_bytes(HELLO_W, &units).unwrap();
    (crate::win32::ApiContext::default(), memory)
}

fn nt(ctx: &crate::win32::ApiContext, memory: &mut Handlers, name: &str, args: &[u64]) -> u64 {
    let outcome = super::call(ctx, memory, name, args).unwrap();
    outcome.wide.unwrap_or(outcome.value as u64)
}

#[test]
fn output_debug_string_a_raises_its_exception_to_the_vectored_handlers() {
    for wide in [true, false] {
        let (ctx, mut memory) = handlers(wide);
        // No vectored handler: nothing to raise to.
        assert_eq!(nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]), 0);
        assert!(memory.seen.is_empty());
        nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x5000]);
        ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        // DBG_PRINTEXCEPTION_C: the length with its NUL, the string
        // itself.
        assert_eq!(memory.seen, vec![(0x5000, 0x4001_0006, vec![12, HELLO as u64], vec!["Hello World".to_string()])], "{wide}");
        assert_eq!(ctx.shared.borrow().last_error, 0xDEAD_BEEF, "the last error as it was");
        // A null string is an empty one.
        memory.seen.clear();
        nt(&ctx, &mut memory, "OutputDebugStringA", &[0]);
        assert_eq!((memory.seen[0].2[0], memory.seen[0].3[0].as_str()), (1, ""));
    }
}

#[test]
fn output_debug_string_raises_inside_its_own_function_not_at_the_caller() {
    // CoreCLR's vectored handler takes an exception whose context is at
    // managed code for managed code's own and throws it there: ILSpy's
    // first Trace.WriteLine (OutputDebugStringW from a P/Invoke) ended
    // it with an SEHException (#58). On Windows the exception is raised
    // inside KERNELBASE; here inside the function's own thunk.
    for wide in [true, false] {
        let (mut ctx, mut memory) = handlers(wide);
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
        let thunk = |ctx: &crate::win32::ApiContext, name: &str| crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", name).unwrap() as u64;
        nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x5000]);
        nt(&ctx, &mut memory, "OutputDebugStringW", &[HELLO_W as u64]);
        let w = thunk(&ctx, "OutputDebugStringW");
        assert_eq!(memory.places, [(w, w), (w, w)], "{wide}");
        memory.places.clear();
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        let a = thunk(&ctx, "OutputDebugStringA");
        assert_eq!(memory.places, [(a, a)], "{wide}");
        assert!((0x7000_0000..0x7100_0000).contains(&a) && a != w);
    }
}

#[test]
fn output_debug_string_w_raises_the_wide_exception_then_the_ansi_one() {
    for wide in [true, false] {
        let (ctx, mut memory) = handlers(wide);
        nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x5000]);
        nt(&ctx, &mut memory, "OutputDebugStringW", &[HELLO_W as u64]);
        // DBG_PRINTEXCEPTION_WIDE_C: (12, the wide string, 12, its ANSI
        // copy), then DBG_PRINTEXCEPTION_C with the same copy.
        assert_eq!(memory.seen.len(), 2, "{wide}");
        let (_, code, info, strings) = memory.seen[0].clone();
        assert_eq!((code, info[0], info[1], info[2]), (0x4001_000A, 12, HELLO_W as u64, 12));
        assert_eq!(strings, ["Hello World", "Hello World"]);
        let (_, code, a_info, strings) = memory.seen[1].clone();
        assert_eq!((code, a_info, strings), (0x4001_0006, vec![12, info[3]], vec!["Hello World".to_string()]));
        // A handler that continues execution ends it at the wide one.
        memory.seen.clear();
        memory.verdicts = vec![CONTINUE_EXECUTION];
        nt(&ctx, &mut memory, "OutputDebugStringW", &[HELLO_W as u64]);
        assert_eq!(memory.seen.iter().map(|seen| seen.1).collect::<Vec<_>>(), [0x4001_000A]);
        // A null wide string: nothing.
        memory.seen.clear();
        nt(&ctx, &mut memory, "OutputDebugStringW", &[0]);
        assert!(memory.seen.is_empty());
    }
}

#[test]
fn the_vectored_handlers_see_it_in_order_until_one_continues() {
    let (ctx, mut memory) = handlers(true);
    nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[0, 0x5000]);
    nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x6000]);
    let third = nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[0, 0x7000]);
    nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
    assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x6000, 0x5000, 0x7000]);
    memory.seen.clear();
    memory.verdicts = vec![0, CONTINUE_EXECUTION];
    nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
    assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x6000, 0x5000]);
    // Removed, it sees no more.
    nt(&ctx, &mut memory, "RemoveVectoredExceptionHandler", &[third]);
    memory.seen.clear();
    nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
    assert_eq!(memory.seen.len(), 2);
}

#[test]
fn continue_handlers_are_a_list_of_their_own_called_after_a_continue() {
    for wide in [true, false] {
        let (ctx, mut memory) = handlers(wide);
        // A continue handler alone: OutputDebugString's own `__except`
        // takes the exception, nothing continues, nothing is called
        // (and the call stays on the path without the lock).
        let first = nt(&ctx, &mut memory, "AddVectoredContinueHandler", &[0, 0x8000]);
        nt(&ctx, &mut memory, "AddVectoredContinueHandler", &[1, 0x8100]);
        assert!(!ctx.shared.borrow().nt.vectored_count.any());
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        assert!(memory.seen.is_empty(), "{wide}");
        // A vectored handler that searches on: no continue.
        nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[0, 0x5000]);
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x5000]);
        // One that continues: the continue handlers follow, the First
        // one first, with the same exception.
        memory.seen.clear();
        memory.verdicts = vec![CONTINUE_EXECUTION];
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        let calls: Vec<(u32, u32)> = memory.seen.iter().map(|seen| (seen.0, seen.1)).collect();
        assert_eq!(calls, [(0x5000, 0x4001_0006), (0x8100, 0x4001_0006), (0x8000, 0x4001_0006)], "{wide}");
        // Each Remove from its own list; 0 for a handle not there.
        assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredExceptionHandler", &[first]), 0);
        assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredContinueHandler", &[first]), 1);
        assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredContinueHandler", &[first]), 0);
        assert_eq!(super::exception_handlers(&ctx).continue_, [0x8100]);
    }
}

#[test]
fn ntdlls_rtl_names_share_kernel32s_lists() {
    // #311: RtlAddVectoredExceptionHandler and the rest are the same
    // functions as KERNEL32's, on the same lists: a handle from one
    // name is removed by the other.
    let (ctx, mut memory) = handlers(true);
    let rtl = nt(&ctx, &mut memory, "RtlAddVectoredExceptionHandler", &[0, 0x5000]);
    nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x6000]);
    let rtl_continue = nt(&ctx, &mut memory, "RtlAddVectoredContinueHandler", &[1, 0x8000]);
    let continue_ = nt(&ctx, &mut memory, "AddVectoredContinueHandler", &[0, 0x8100]);
    let lists = super::exception_handlers(&ctx);
    assert_eq!((lists.exception, lists.continue_), (vec![0x6000, 0x5000], vec![0x8000, 0x8100]));
    assert!(ctx.shared.borrow().nt.vectored_count.any());
    // Each name removes from its own list only.
    assert_eq!(nt(&ctx, &mut memory, "RtlRemoveVectoredContinueHandler", &[rtl]), 0);
    assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredExceptionHandler", &[rtl]), 1);
    assert_eq!(nt(&ctx, &mut memory, "RtlRemoveVectoredExceptionHandler", &[rtl_continue]), 0);
    assert_eq!(nt(&ctx, &mut memory, "RtlRemoveVectoredContinueHandler", &[continue_]), 1);
    assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredContinueHandler", &[rtl_continue]), 1);
    let lists = super::exception_handlers(&ctx);
    assert_eq!((lists.exception, lists.continue_), (vec![0x6000], vec![]));
    // They raise OutputDebugString's exception as KERNEL32's do.
    nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
    assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x6000]);
}
