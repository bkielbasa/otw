//! SetThreadContext of the calling thread and the ContextFlags
//! GetThreadContext and SetThreadContext take, replaying `ctx1108.c`
//! round 1105 (testdata/ctx1108-windows.txt for x64,
//! ctx1108-x86-windows.txt for x86, Windows Server 2025, #1105).

use super::*;
use crate::kernel::memory::{Registers, Resume};
use crate::win32::nt6::testing::Sparse;

const KEPT64: &str = include_str!("../testdata/ctx1108-windows.txt");
const KEPT32: &str = include_str!("../testdata/ctx1108-x86-windows.txt");

fn kept(file: &str, start: &str) -> String {
    file.lines().find(|line| line.starts_with(start)).unwrap_or_else(|| panic!("no {start:?} line")).to_string()
}

/// The word after `name` in `line`.
fn word<'a>(line: &'a str, name: &str) -> &'a str {
    let words: Vec<&str> = line.split_whitespace().collect();
    let at = words.iter().position(|w| *w == name).unwrap_or_else(|| panic!("no {name} in {line}"));
    words[at + 1]
}

fn hex(text: &str) -> u64 {
    u64::from_str_radix(text.trim_end_matches(')').trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("{text}"))
}

/// The calling thread: its registers at its call (the return address at
/// its stack pointer), the resume asked for.
struct Own {
    memory: Sparse,
    x64: bool,
    at_call: FullRegisters,
    full: Option<FullRegisters>,
    resume: Option<Resume>,
}

const RETURN: u64 = 0x40_1500;
const SP: u64 = 0x8_0F00;
const CONTEXT: u32 = 0x2_0000;

impl Own {
    fn new(x64: bool) -> Own {
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let _ = if x64 { memory.write_u64(SP as u32, RETURN) } else { memory.write_u32(SP as u32, RETURN as u32) };
        let mut at_call = FullRegisters { rip: 0x7000_0010, eflags: 0x246, ..FullRegisters::default() };
        // Every register its own value: 0x100 + its number (Rsp the stack).
        for (slot, value) in at_call.gpr.iter_mut().enumerate() {
            *value = 0x100 + slot as u64;
        }
        at_call.gpr[4] = SP;
        Own { memory, x64, at_call, full: None, resume: None }
    }
}

impl GuestMemory for Own {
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
        if self.x64 { 8 } else { 4 }
    }
    fn current_thread(&self) -> u32 {
        1
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        self.x64.then(|| self.at_call.clone())
    }
    fn registers(&mut self) -> Option<Registers> {
        let r = |slot: usize| self.at_call.gpr[slot] as u32;
        Some(Registers { eax: r(0), ecx: r(1), edx: r(2), ebx: r(3), esp: r(4), ebp: r(5), esi: r(6), edi: r(7) })
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resume = Some(resume);
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.full = Some(registers);
    }
}

/// The CONTEXT the probe's child set itself to: a stub's PC and a stack
/// pointer 0x1000 below (CONTROL), the integer registers 0x55, 0x1111,
/// 0x4444, 0x3333, 0x5555, 0x6666, 0x7777, 0x8888 and R12 0xCCCC
/// (`set_integers`), EFlags 0x2C7.
const STUB: u64 = 0x3_0000;
const NEW_SP: u64 = 0x7_EEF8;

fn write_set(own: &mut Own, flags: u32) {
    let x64 = own.x64;
    let size = if x64 { 0x4D0 } else { 0x2CC };
    let _ = own.memory.write_bytes(CONTEXT, &vec![0u8; size]);
    let put = |own: &mut Own, at: u32, value: u64| {
        let _ = if x64 { own.memory.write_u64(CONTEXT + at, value) } else { own.memory.write_u32(CONTEXT + at, value as u32) };
    };
    if x64 {
        let _ = own.memory.write_u32(CONTEXT + 0x30, flags | 0x10_0000);
        let _ = own.memory.write_u32(CONTEXT + 0x44, 0x2C7);
        for (at, value) in [(0x78, 0x55), (0x80, 0x1111), (0x88, 0x4444), (0x90, 0x3333), (0xA0, 0x5555), (0xA8, 0x6666), (0xB0, 0x7777), (0xB8, 0x8888), (0xD8, 0xCCCC), (0x98, NEW_SP), (0xF8, STUB)] {
            put(own, at, value);
        }
    } else {
        let _ = own.memory.write_u32(CONTEXT, flags | 0x1_0000);
        for (at, value) in [(0xB0, 0x55), (0xAC, 0x1111), (0xA8, 0x4444), (0xA4, 0x3333), (0xB4, 0x5555), (0xA0, 0x6666), (0x9C, 0x7777), (0xC4, NEW_SP), (0xB8, STUB), (0xC0, 0x2C7)] {
            put(own, at, value);
        }
    }
}

/// What a register named in a kept line is in the landing: "pc" the new
/// PC, "sp" the new stack pointer, a number itself.
fn expected(text: &str) -> Option<u64> {
    match text {
        "pc" => Some(STUB),
        "sp" => Some(NEW_SP),
        _ if text.starts_with("0x") || text == "0" => Some(hex(text)),
        _ => None,
    }
}

#[test]
fn the_calling_thread_set_with_control_goes_on_at_the_new_pc_with_the_registers_windows_gives() {
    let ctx = ApiContext::default();
    // x64: "self control" and "self control+integer", their "regs" lines.
    for (flags, tag) in [(CONTEXT_CONTROL, "self control"), (CONTEXT_CONTROL | CONTEXT_INTEGER, "self control+integer")] {
        let mut own = Own::new(true);
        write_set(&mut own, flags);
        assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
        let full = own.full.clone().expect("it goes on elsewhere");
        let line = kept(KEPT64, &format!("{tag}: get"));
        let regs = kept(KEPT64, &format!("{tag} regs:"));
        assert_eq!((full.rip, full.gpr[4]), (STUB, NEW_SP), "{line}");
        assert!(line.contains("sp-same 1"), "{line}");
        for (name, slot) in [("rax", 0), ("rcx", 1), ("rdx", 2), ("r8", 8), ("r9", 9), ("r10", 10), ("r11", 11)] {
            let want = expected(word(&regs, name)).unwrap_or_else(|| panic!("{regs}: {name}"));
            assert_eq!(full.gpr[slot], want, "{regs}: {name}");
        }
        // The registers a function keeps: as set with CONTEXT_INTEGER,
        // else as they were ("rbx other").
        for (name, slot) in [("rbx", 3), ("rbp", 5), ("rsi", 6), ("rdi", 7), ("r12", 12)] {
            match expected(word(&line, name)) {
                Some(value) if flags & CONTEXT_INTEGER != 0 => assert_eq!(full.gpr[slot], value, "{line}: {name}"),
                _ => assert_eq!(full.gpr[slot], own.at_call.gpr[slot], "{line}: {name}"),
            }
        }
    }
    // x86: Eax 0, Ecx and Edx as set with CONTEXT_INTEGER, else 0; Ebp
    // (CONTROL there) as set.
    for (flags, tag) in [(CONTEXT_CONTROL, "self control"), (CONTEXT_CONTROL | CONTEXT_INTEGER, "self control+integer")] {
        let mut own = Own::new(false);
        write_set(&mut own, flags);
        assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
        let resume = own.resume.expect("it goes on elsewhere");
        let line = kept(KEPT32, &format!("{tag}: get"));
        let [eax, ebx, ecx, edx, esi, edi] = resume.regs.unwrap();
        assert_eq!((u64::from(resume.eip), u64::from(resume.esp), resume.ebp), (STUB, NEW_SP, 0x5555), "{line}");
        for (name, value) in [("eax", eax), ("ecx", ecx), ("edx", edx)] {
            assert_eq!(Some(u64::from(value)), expected(word(&line, name)), "{line}: {name}");
        }
        for (name, value, slot) in [("ebx", ebx, 3), ("esi", esi, 6), ("edi", edi, 7)] {
            match expected(word(&line, name)) {
                Some(set) if flags & CONTEXT_INTEGER != 0 => assert_eq!(u64::from(value), set, "{line}: {name}"),
                _ => assert_eq!(u64::from(value), own.at_call.gpr[slot], "{line}: {name}"),
            }
        }
        assert_eq!(resume.eflags, Some(0x2C5), "EFlags as kept");
    }
}

#[test]
fn the_calling_thread_set_without_control_returns_true_with_the_registers_set() {
    let ctx = ApiContext::default();
    // x64 "self integer": the call returns (Rax 1), the registers a
    // function keeps as set; the PC and stack pointer where it returns.
    let mut own = Own::new(true);
    write_set(&mut own, CONTEXT_INTEGER);
    assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
    let full = own.full.clone().unwrap();
    let line = kept(KEPT64, "self integer: get");
    assert_eq!((full.rip, full.gpr[4]), (RETURN, SP + 8), "{line}");
    assert_eq!(full.gpr[0], hex(word(&line, "rax")), "{line}");
    for (name, slot) in [("rbx", 3), ("rbp", 5), ("rsi", 6), ("rdi", 7), ("r12", 12)] {
        assert_eq!(full.gpr[slot], hex(word(&line, name)), "{line}: {name}");
    }
    // (The others as the call leaves them: OTW's own.)
    assert_eq!((full.gpr[1], full.gpr[8]), (own.at_call.gpr[1], own.at_call.gpr[8]));
    // x86: every integer register but Eax as set, Eax 1; Ebp as it was;
    // the stdcall's arguments gone.
    let mut own = Own::new(false);
    write_set(&mut own, CONTEXT_INTEGER);
    assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
    let resume = own.resume.unwrap();
    let line = kept(KEPT32, "self integer: get");
    let [eax, ebx, ecx, edx, esi, edi] = resume.regs.unwrap();
    assert_eq!((u64::from(resume.eip), u64::from(resume.esp), u64::from(resume.ebp)), (RETURN, SP + 12, own.at_call.gpr[5]), "{line}");
    for (name, value) in [("eax", eax), ("ebx", ebx), ("ecx", ecx), ("edx", edx), ("esi", esi), ("edi", edi)] {
        assert_eq!(u64::from(value), hex(word(&line, name)), "{line}: {name}");
    }
    // No part that changes a register ("flags set self 0x100000: set 1"):
    // the call returns as any does.
    let mut own = Own::new(true);
    write_set(&mut own, 0);
    assert!(kept(KEPT64, "flags set self").ends_with("set 1 error 0"));
    assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
    assert!(own.full.is_none() && own.resume.is_none());
}

#[test]
fn context_flags_are_refused_and_answered_as_on_windows() {
    // "flags spin 0x...: get G error E flags 0x...", "flags set 0x...:
    // set S error E": a plain CONTEXT, nothing after it.
    for (file, x64) in [(KEPT64, true), (KEPT32, false)] {
        let kind = if x64 { 0x10_0000 } else { 0x1_0000 };
        let mut lines = 0;
        for line in file.lines().filter(|l| l.starts_with("flags ")) {
            let (head, rest) = line.split_once(": ").unwrap();
            let flags = hex(head.rsplit(' ').next().unwrap()) as u32;
            let get = rest.starts_with("get");
            let mut memory = Sparse::new(if x64 { 8 } else { 4 });
            let ok = rest.split_whitespace().nth(1).unwrap() == "1";
            // (The error in decimal.)
            let error: u32 = word(rest, "error").parse().unwrap();
            let checked = check_flags(&mut memory, u64::from(CONTEXT), flags, x64, false, get);
            assert_eq!(checked, if ok { Ok(()) } else { Err(error) }, "{line}");
            if get && ok {
                let in_call = head.starts_with("flags self") || head.starts_with("flags waiting");
                assert_eq!(u64::from(answered_flags(flags, kind, x64, false, in_call)), hex(word(rest, "flags")), "{line}");
            }
            lines += 1;
        }
        assert_eq!(lines, 14, "{x64}");
    }
}

#[test]
fn eflags_set_are_kept_as_windows_keeps_them() {
    for file in [KEPT64, KEPT32] {
        assert_eq!(kept_eflags(0xFFFF_FFFF), hex(word(&kept(file, "segments set"), "eflags")));
    }
    // R11 where the calling thread goes on: the EFlags set, as kept.
    let regs = kept(KEPT64, "self control regs:");
    assert_eq!(kept_eflags(hex(word(&regs, "set"))), hex(word(&regs, "r11")), "{regs}");
}

#[test]
fn initialize_context_lays_out_context_ex_as_windows_does_for_the_legacy_state() {
    // "context_ex legacy 0x...: ok 1 len L at +0x0 flags F ex a b c d e
    // f": InitializeContext2 with the legacy features' mask; the XSAVE
    // area's offset (in decimal: 80, x86 60) follows the CONTEXT's place
    // modulo 64 (malloc's buffer: x64's at 0x20 modulo 64, x86's at 0x38).
    for (file, x64, place) in [(KEPT64, true, 0x1_0020u32), (KEPT32, false, 0x1_0038)] {
        let mut lines = 0;
        for line in file.lines().filter(|l| l.starts_with("context_ex legacy 0x")) {
            let flags = hex(line.split_whitespace().nth(2).unwrap().trim_end_matches(':')) as u32;
            assert_eq!(u64::from(init_length(flags, x64)), hex(word(line, "len")), "{line}");
            let ex = init_context_ex(place, flags, x64);
            let words: Vec<&str> = line.split_whitespace().skip_while(|w| *w != "ex").skip(1).collect();
            for (i, text) in words.iter().enumerate() {
                let value = u32::from_le_bytes(ex[i * 4..i * 4 + 4].try_into().unwrap());
                let want = if let Some(n) = text.strip_prefix('-') { (-(n.parse::<i64>().unwrap())) as u32 } else if text.starts_with("0x") { hex(text) as u32 } else { text.parse().unwrap() };
                assert_eq!(value, want, "{line}: word {i}");
            }
            lines += 1;
        }
        assert_eq!(lines, 3, "{x64}");
    }
}

#[test]
fn a_context_from_initialize_context_takes_xstate_and_gets_its_header() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let _ = memory.write_u32(0x100, 0x1000);
    let flags = 0x10_005F;
    assert_eq!(crate::win32::nt6::testing::call(&ctx, &mut memory, "InitializeContext", &[0x4_0000, flags, 0x108, 0x100]), 1);
    assert_eq!(memory.read_u32(0x100), Some(0x56F));
    let context = memory.read_u64(0x108).unwrap() as u32;
    assert_eq!(context, 0x4_0000);
    assert_eq!(check_flags(&mut memory, u64::from(context), flags as u32, true, false, true), Ok(()));
    // A plain CONTEXT (zeros after it): ERROR_INVALID_PARAMETER.
    assert_eq!(check_flags(&mut memory, 0x6_0000, flags as u32, true, false, true), Err(87));
    // The header GetThreadContext writes ("context_ex legacy get 1 ...
    // header 00 00 00 00 00 00 00 00 03 00 00 00 00 00 00 80 ...").
    let _ = memory.write_bytes(context + 0x4D0 + 48, &[0xEE; 64]);
    write_xstate(&mut memory, u64::from(context), true, false);
    let line = kept(KEPT64, "context_ex legacy get 1 error 0 flags 0x10005f");
    let header: Vec<u8> = line.split_whitespace().skip_while(|w| *w != "header").skip(1).map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
    assert_eq!(memory.read_bytes(context + 0x4D0 + 48, header.len()).unwrap(), header);
}

/// A process with NTDLL's export stubs written (its system call stubs).
fn with_ntdll(own: &mut Own) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    ctx.shared.borrow_mut().x64 = own.x64;
    crate::win32::nt::ntdll_exports(&ctx, own);
    ctx
}

/// The context a thread's own GetThreadContext gives (#1722): the PC in
/// NtGetContextThread's stub, at its `ret` past the system call ("self
/// again control: ... pc ntdll NtGetContextThread+0x14", x86 +0xC), the
/// stack pointer at the return address.
#[test]
fn the_calling_threads_own_context_is_inside_nt_get_context_thread() {
    for (x64, file) in [(true, KEPT64), (false, KEPT32)] {
        let mut own = Own::new(x64);
        let ctx = with_ntdll(&mut own);
        let line = kept(file, "self again control:");
        assert!(line.contains("pc ntdll NtGetContextThread+") && line.contains("passes 1"), "{line}");
        let mut full = own.at_call.clone();
        crate::kernel::memory::at_call_return(&mut full, x64, false, &mut |va| own.memory.read_ptr(va as u32));
        shape_own(&ctx, &mut full, x64);
        let (pc, service) = crate::win32::nt::service_stub_return(&ctx, "NtGetContextThread").unwrap();
        assert_eq!((full.rip, full.gpr[4]), (u64::from(pc), SP), "{line}");
        assert_eq!(full.gpr[0], if x64 { u64::from(service) } else { 0 });
        // A `ret` there (x86's `ret 8`, its two arguments).
        let ret = own.memory.read_bytes(pc, 3).unwrap();
        if x64 {
            assert_eq!(ret[0], 0xC3);
        } else {
            assert_eq!(ret, [0xC2, 8, 0]);
        }
    }
}

/// That context set back with CONTROL or FULL from where GetThreadContext
/// was called: SetThreadContext returns TRUE once ("passes 1 ... set
/// 101"), GetThreadContext's return not run again.
#[test]
fn the_calling_threads_own_context_set_back_returns_true_once() {
    for (x64, file) in [(true, KEPT64), (false, KEPT32)] {
        for (tag, flags) in [("self again control:", CONTEXT_CONTROL), ("self again full:", if x64 { 0xB } else { 0x7 })] {
            let line = kept(file, tag);
            assert!(line.contains("passes 1") && line.contains("set 101 error 0"), "{line}");
            let mut own = Own::new(x64);
            let ctx = with_ntdll(&mut own);
            let pc = u64::from(crate::win32::nt::service_stub_return(&ctx, "NtGetContextThread").unwrap().0);
            write_set(&mut own, flags);
            let put = |own: &mut Own, at: u32, value: u64| {
                let _ = if x64 { own.memory.write_u64(CONTEXT + at, value) } else { own.memory.write_u32(CONTEXT + at, value as u32) };
            };
            // The PC and stack pointer GetThreadContext gave: the stack
            // slot holds SetThreadContext's return address now.
            let (pc_at, sp_at) = if x64 { (0xF8, 0x98) } else { (0xB8, 0xC4) };
            put(&mut own, pc_at, pc);
            put(&mut own, sp_at, SP);
            assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()), "{tag}");
            match own.full.clone() {
                // x64's FULL has its x87 and SSE state: the thread goes on
                // where the call returns, TRUE.
                Some(full) => {
                    assert!(x64 && flags & CONTEXT_FLOATING_POINT_X64 != 0, "{tag}");
                    assert_eq!((full.rip, full.gpr[4], full.gpr[0]), (RETURN, SP + 8, 1), "{tag}");
                    assert_eq!(full.gpr[3], own.at_call.gpr[3], "the registers as at the call");
                }
                None => assert!(own.resume.is_none(), "{tag}: the call returns TRUE where it was made"),
            }
        }
    }
    // Set from a deeper frame: the `ret` returns to the address its stack
    // pointer holds now, TRUE.
    let mut own = Own::new(true);
    let ctx = with_ntdll(&mut own);
    let pc = u64::from(crate::win32::nt::service_stub_return(&ctx, "NtGetContextThread").unwrap().0);
    write_set(&mut own, CONTEXT_CONTROL);
    let _ = own.memory.write_u64(CONTEXT + 0xF8, pc);
    let _ = own.memory.write_u64(CONTEXT + 0x98, SP + 0x40);
    let _ = own.memory.write_u64(SP as u32 + 0x40, 0x40_2222);
    assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
    let full = own.full.unwrap();
    assert_eq!((full.rip, full.gpr[4], full.gpr[0]), (0x40_2222, SP + 0x48, 1));
}

/// A 32-bit thread's SetThreadContext of itself with
/// CONTEXT_FLOATING_POINT or CONTEXT_EXTENDED_REGISTERS applies its x87
/// and SSE state, as x64's does ("x87 after float: float cw 0xe7f",
/// "x87 after ext: ext 7f 0c ... c0 1f", #1722): it returns TRUE where it
/// was called with them.
#[test]
fn a_32_bit_threads_own_x87_and_sse_state_set_is_applied() {
    let ctx = ApiContext::default();
    // FloatSave: the control word.
    let line = kept(KEPT32, "x87 after float: float");
    let cw = hex(word(&line, "cw")) as u16;
    let mut own = Own::new(false);
    write_set(&mut own, 0x8);
    let _ = own.memory.write_bytes(CONTEXT + 0x1C, &cw.to_le_bytes());
    let _ = own.memory.write_u32(CONTEXT + 0x1C + 8, 0xFFFF);
    assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
    let full = own.full.clone().expect("its x87 state applied");
    assert_eq!(full.x87_image()[..2], cw.to_le_bytes(), "{line}");
    assert_eq!((full.rip, full.gpr[4], full.gpr[0]), (RETURN, SP + 12, 1));
    assert!(own.resume.is_none());
    // ExtendedRegisters: the FXSAVE image, MXCSR and XMM0.
    let line = kept(KEPT32, "x87 after ext: ext");
    let mut own = Own::new(false);
    write_set(&mut own, 0x20);
    let mut area = [0u8; 160 + 16];
    area[..2].copy_from_slice(&0xC7Fu16.to_le_bytes());
    area[24..28].copy_from_slice(&0x1FC0u32.to_le_bytes());
    area[160..164].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    let _ = own.memory.write_bytes(CONTEXT + 0xCC, &area);
    assert!(line.contains("ext 7f 0c") && line.contains("c0 1f"), "{line}");
    assert_eq!(set_own(&ctx, &mut own, u64::from(CONTEXT)), Ok(()));
    let full = own.full.expect("its SSE state applied");
    assert_eq!(full.x87_image()[..2], 0xC7Fu16.to_le_bytes());
    assert_eq!(full.mxcsr, 0x1FC0);
    assert_eq!(full.xmm[0][..4], 0x1234_5678u32.to_le_bytes());
}
