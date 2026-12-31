//! `_setjmp3` and `longjmp` of a 32-bit program (#2165) as Windows has
//! them (`reg2162.c` `jmp`, the x86 run: the `x86 jmp` lines of
//! `testdata/reg2162-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::memory::Registers;
// (The UCRT's: the call a program makes.)
use crate::win32::ucrt::call;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/reg2162-windows.txt");
const TIB: u32 = 0x7FFD_E000;
const TOP: u32 = 0x0E00_0000;
/// The stack pointer at `_setjmp3`'s entry: its return address there.
const ESP: u32 = TOP - 0x1000;
const BACK: u32 = 0x0040_2345;
const BUFFER: u32 = TOP - 0x800;
const UNWIND_FUNC: u32 = 0x0040_1500;
const FINALLY_HANDLER: u32 = 0x0040_1600;

fn measured(prefix: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix)).unwrap_or_else(|| panic!("{prefix} measured"))
}

/// A 32-bit thread: its registers, its exception chain at FS:[0], and the
/// guest functions it was called back at.
struct Thread {
    m: Sparse,
    regs: Registers,
    resume: Option<Resume>,
    called: Vec<(u32, Vec<u32>)>,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(self.regs)
    }
    fn resume_pending(&self) -> bool {
        self.resume.is_some()
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resume = Some(resume);
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        self.called.push((func, args.to_vec()));
        // (A frame handler unwinding: ExceptionContinueSearch.)
        Some(1)
    }
}

impl Thread {
    fn new() -> Self {
        let mut t = Self {
            m: Sparse::new(4),
            regs: Registers { eax: 0xAAAA, ebx: 0xB0B0, ecx: 0xC0C0, edx: 0xD0D0, esi: 0x5151, edi: 0xD1D1, ebp: TOP - 0x40, esp: ESP },
            resume: None,
            called: Vec::new(),
        };
        // The stack's limits (NT_TIB StackBase, StackLimit), an empty chain.
        t.m.write_u32(TIB + 4, TOP).unwrap();
        t.m.write_u32(TIB + 8, TOP - 0x10_0000).unwrap();
        t.m.write_u32(TIB, u32::MAX).unwrap();
        t.m.write_u32(ESP, BACK).unwrap();
        t
    }

    /// An EH3 registration (next, handler, scope table, try level) at
    /// `at`, linked in at FS:[0].
    fn register(&mut self, at: u32, handler: u32, level: u32) {
        let next = rd(&mut self.m, TIB);
        for (i, value) in [next, handler, 0x0040_3000, level].into_iter().enumerate() {
            self.m.write_u32(at + 4 * i as u32, value).unwrap();
        }
        self.m.write_u32(TIB, at).unwrap();
    }

    /// `_setjmp3(BUFFER, count, extra...)`: the arguments after the
    /// return address, the buffer filled with 0xCC first.
    fn set_jump3(&mut self, ctx: &ApiContext, extra: &[u32]) -> u32 {
        self.m.write_bytes(BUFFER, &[0xCC; 64]).unwrap();
        let count = extra.len() as u32;
        for (i, value) in [BUFFER, count].iter().chain(extra).enumerate() {
            self.m.write_u32(ESP + 4 + 4 * i as u32, *value).unwrap();
        }
        call(ctx, self, "_setjmp3", &[u64::from(BUFFER), u64::from(count)]).unwrap().value
    }

    /// The buffer as the probe prints it, from its own registers'
    /// values (`ebp ebx edi esi esp-N eip-in-caller fs0 ...`).
    fn shown(&mut self, fs0: u32) -> String {
        let field = |t: &mut Self, i: u32| rd(&mut t.m, BUFFER + 4 * i);
        let mut out = Vec::new();
        let named = [(0, self.regs.ebp, "ebp"), (1, self.regs.ebx, "ebx"), (2, self.regs.edi, "edi"), (3, self.regs.esi, "esi")];
        for (i, value, name) in named {
            assert_eq!(field(self, i), value, "{name}");
            out.push(name.to_string());
        }
        assert_eq!(field(self, 4), ESP);
        // (The caller's stack pointer before it pushed: the arguments
        // and the return address above.)
        let count = rd(&mut self.m, ESP + 8);
        out.push(format!("esp-{}", 12 + 4 * count));
        assert_eq!(field(self, 5), BACK);
        out.push("eip-in-caller".into());
        assert_eq!(field(self, 6), fs0);
        out.push("fs0".into());
        for i in 7..16 {
            let value = field(self, i);
            out.push(match value {
                0xCCCC_CCCC => "untouched".into(),
                COOKIE if i == 8 => "VC20".into(),
                UNWIND_FUNC if i == 9 => "ptr".into(),
                v => format!("{v:x}"),
            });
        }
        out.join(" ")
    }
}

#[test]
fn setjmp3_saves_the_frame_and_its_arguments_as_windows() {
    let ctx = ApiContext::default();
    let mut t = Thread::new();
    let fs0 = TOP - 0x200;
    t.register(fs0, FINALLY_HANDLER, 0);
    assert_eq!(t.set_jump3(&ctx, &[]), 0);
    assert_eq!(t.shown(fs0), measured("x86 jmp direct-0 "));
    // In a second nested __try: the registration's level.
    t.m.write_u32(fs0 + 12, 1).unwrap();
    t.set_jump3(&ctx, &[]);
    assert_eq!(t.shown(fs0), measured("x86 jmp in-try2-direct-0 "));
    // (Count 1: Windows faults reading on; the line before the fault.)
    assert_eq!(measured("x86 jmp direct-1 exception="), "C0000005");
    for count in 1..=5u32 {
        let extra: Vec<u32> = [UNWIND_FUNC, 0x22, 0x33, 0x44, 0x55].into_iter().take(count as usize).collect();
        t.set_jump3(&ctx, &extra);
        assert_eq!(t.shown(fs0), format!("ebp {}", measured(&format!("x86 jmp direct-{count} ebp "))), "count {count}");
    }
    assert!(t.called.is_empty() && t.resume.is_none());
}

#[test]
fn longjmp_returns_from_setjmp3_with_its_value_or_1() {
    let ctx = ApiContext::default();
    let mut t = Thread::new();
    t.set_jump3(&ctx, &[]);
    let saved = t.regs;
    t.regs = Registers { esp: ESP - 0x300, ebp: ESP - 0x280, ecx: 0xC1, edx: 0xD1, ..Default::default() };
    for (value, line) in [(0, "x86 jmp longjmp-0 returns="), (5, "x86 jmp longjmp-5 returns=")] {
        call(&ctx, &mut t, "longjmp", &[u64::from(BUFFER), value]).unwrap();
        let resume = t.resume.take().expect("resumed");
        assert_eq!(resume.regs.unwrap()[0].to_string(), measured(line));
        assert_eq!((resume.eip, resume.esp, resume.ebp), (BACK, ESP + 4, saved.ebp));
        let [_, ebx, ecx, edx, esi, edi] = resume.regs.unwrap();
        assert_eq!((ebx, esi, edi), (saved.ebx, saved.esi, saved.edi));
        // (ECX and EDX are scratch: as longjmp left them.)
        assert_eq!((ecx, edx), (0xC1, 0xD1));
    }
    assert!(t.called.is_empty());
}

/// `through-finally`: a `__try`/`__finally` registered after the
/// buffer's frame runs (its handler called to unwind) before the jump,
/// and leaves the chain; then the buffer's UnwindFunc is called with it.
#[test]
fn longjmp_unwinds_the_frames_registered_after_the_buffers() {
    assert_eq!(measured("x86 jmp through-finally "), "returns=7 finally=1");
    let ctx = ApiContext::default();
    let mut t = Thread::new();
    let outer = TOP - 0x200;
    t.register(outer, FINALLY_HANDLER, 0);
    t.set_jump3(&ctx, &[UNWIND_FUNC, 0, 0x33]);
    let inner = TOP - 0x2000;
    t.register(inner, FINALLY_HANDLER + 0x10, 0);
    t.regs.esp = TOP - 0x2100;
    call(&ctx, &mut t, "longjmp", &[u64::from(BUFFER), 7]).unwrap();
    assert_eq!(t.called.len(), 2, "{:x?}", t.called);
    let (handler, args) = &t.called[0];
    assert_eq!((*handler, args[1]), (FINALLY_HANDLER + 0x10, inner));
    // A STATUS_UNWIND record, flags EH_UNWINDING.
    assert_eq!((rd(&mut t.m, args[0]), rd(&mut t.m, args[0] + 4) & 2), (0xC000_0027, 2));
    assert_eq!(t.called[1], (UNWIND_FUNC, vec![BUFFER]));
    assert_eq!(rd(&mut t.m, TIB), outer, "the chain back at the buffer's registration");
    assert_eq!(t.resume.unwrap().regs.unwrap()[0], 7);
}
