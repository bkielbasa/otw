//! Fibers in guest code (#2152): small x64 and x86 programs run under
//! `otw-x86emu` (the CPU the aarch64 kernel runs x86 programs with),
//! their calls of KERNEL32's fiber functions made as the runners make
//! them (the thread's registers as the call sees them; a resume the call
//! asks for applied, else the return value and the return), against
//! what Windows answered `fib2152.c` (`testdata/fib2152-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::Registers;
use crate::kernel::x86emu::{self, reg, Cpu, Mode, Seg};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/fib2152-windows.txt");

/// The functions the programs call, each at a thunk of its own.
const FUNCTIONS: [&str; 8] = [
    "ConvertThreadToFiber",
    "CreateFiber",
    "SwitchToFiber",
    "DeleteFiber",
    "IsThreadAFiber",
    "ConvertFiberToThread",
    "CreateFiberEx",
    "ConvertThreadToFiberEx",
];
const THUNKS: u64 = 0x7F00_0000;
const MAIN: u64 = 0x0040_1000;
const FIBER_B: u64 = 0x0040_2000;
const RETURNS: u64 = 0x0040_3000;
const DONE: u64 = 0x0040_FFF0;
const DATA: u64 = 0x0050_0000;
const TEB: u32 = 0x7FFD_0000;
const STACK_TOP: u64 = 0x0E00_0000;
const FLS_CALLBACK: u64 = 0x0040_5000;
/// The dynamic thunks' base (`kernel32::import_thunk`).
const DYNAMIC: u32 = 0x7E00_0000;

fn thunk(name: &str) -> u64 {
    THUNKS + 0x10 * FUNCTIONS.iter().position(|&n| n == name).unwrap() as u64
}

/// A thread of a 64-bit or 32-bit process on the interpreter.
struct Run {
    memory: Sparse,
    wide: bool,
    full: FullRegisters,
    regs: Registers,
    resumed_full: Option<FullRegisters>,
    resumed: Option<Resume>,
    next_region: u32,
    guest_calls: Vec<(u64, Vec<u64>)>,
}

impl GuestMemory for Run {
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
        if self.wide { 8 } else { 4 }
    }
    fn current_tib(&self) -> u32 {
        TEB
    }
    fn current_thread(&self) -> u32 {
        4100
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(self.regs)
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.full.clone())
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed_full = Some(registers);
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resumed = Some(resume);
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let at = self.next_region;
        self.next_region += (size + 0xFFFF) & !0xFFFF;
        Some(at)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.guest_calls.push((func, args.to_vec()));
        Some(0)
    }
}

impl x86emu::Memory for Run {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), x86emu::Fault> {
        let bytes = GuestMemory::read_bytes(self, address as u32, buf.len()).ok_or(x86emu::Fault { address, access: x86emu::Access::Read })?;
        buf.copy_from_slice(&bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), x86emu::Fault> {
        GuestMemory::write_bytes(self, address as u32, data).ok_or(x86emu::Fault { address, access: x86emu::Access::Write })
    }
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, x86emu::Fault> {
        x86emu::Memory::read(self, address, buf).map(|()| buf.len())
    }
}

/// How a program ran: its data block's words and the thread's end.
struct Ran {
    run: Run,
    exit: Option<u32>,
}

impl Ran {
    fn q(&mut self, offset: u64) -> u64 {
        self.run.read_u64_at(DATA + offset).unwrap()
    }
    fn d(&mut self, offset: u64) -> u32 {
        self.run.read_u32_at(DATA + offset).unwrap()
    }
}

/// A process's context whose dynamic thunks are at [`DYNAMIC`].
fn process(wide: bool) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = wide;
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_string(), DYNAMIC)].into_iter().collect());
    ctx
}

fn run(ctx: &ApiContext, wide: bool, code: &[(u64, Vec<u8>)]) -> Ran {
    let mut run = Run {
        memory: Sparse::new(if wide { 8 } else { 4 }),
        wide,
        full: FullRegisters::default(),
        regs: Registers::default(),
        resumed_full: None,
        resumed: None,
        next_region: 0x3000_0000,
        guest_calls: Vec::new(),
    };
    for (at, bytes) in code {
        run.write_bytes(*at as u32, bytes).unwrap();
    }
    // The thread's TEB: its stack, FiberData's 0x1E00 and SameTebFlags'
    // 0x420 (Windows' before the thread is a fiber), an exception chain.
    let t = teb_fields(wide);
    let teb = u64::from(TEB);
    let (put, width): (fn(&mut Run, u64, u64), u64) = if wide {
        (|r, at, v| r.write_u64_at(at, v).unwrap(), 8)
    } else {
        (|r, at, v| r.write_u32_at(at, v as u32).unwrap(), 4)
    };
    put(&mut run, teb + t.exception_list, if wide { 0 } else { 0x0DFF_F000 });
    put(&mut run, teb + t.stack_base, STACK_TOP);
    put(&mut run, teb + t.stack_limit, STACK_TOP - 0x4000);
    put(&mut run, teb + t.fiber_data, 0x1E00);
    put(&mut run, teb + t.deallocation, STACK_TOP - 0x10_0000);
    run.write_bytes_at(teb + t.same_teb_flags, &0x420u16.to_le_bytes()).unwrap();
    let _ = width;
    let returned = crate::win32::kernel32::dynamic_thunk(ctx, "KERNEL32.dll", RETURNED).map(u64::from).expect("the fiber's return thunk");
    let mut cpu = Cpu::new();
    cpu.ext.fpu.cw = super::super::ctx_state::FRESH_FCW;
    if wide {
        cpu.mode = Mode::Long64;
        cpu.base[Seg::Gs as usize] = teb;
        cpu.gpr[reg::ESP] = STACK_TOP - 0x1008;
    } else {
        cpu.base[Seg::Fs as usize] = teb;
        cpu.gpr[reg::ESP] = STACK_TOP - 0x1004;
    }
    cpu.rip = MAIN;
    for _ in 0..10_000 {
        if cpu.rip == DONE {
            return Ran { run, exit: None };
        }
        if cpu.rip == returned {
            let outcome = super::super::call(ctx, &mut run, RETURNED, &[]).expect("the thread ends");
            return Ran { run, exit: outcome.exit_code };
        }
        if let Some(&name) = (cpu.rip >= THUNKS).then(|| FUNCTIONS.get(((cpu.rip - THUNKS) / 0x10) as usize)).flatten() {
            if let Some(exit) = api(ctx, &mut run, &mut cpu, name) {
                return Ran { run, exit: Some(exit) };
            }
            continue;
        }
        cpu.step(&mut run).unwrap_or_else(|exit| panic!("{exit:?} at {:#x}", cpu.rip));
    }
    panic!("the program runs on and on, at {:#x}", cpu.rip);
}

/// A call of `name` as the runners make it; the thread's exit code if it
/// ended.
fn api(ctx: &ApiContext, run: &mut Run, cpu: &mut Cpu, name: &str) -> Option<u32> {
    let count = arg_count(name).unwrap();
    run.full = crate::kernel::x86guest::cpu_registers(cpu);
    let args: Vec<u64> = if run.wide {
        [reg::ECX, reg::EDX, 8, 9].iter().map(|&r| cpu.gpr[r]).chain([run.read_u64_at(cpu.gpr[reg::ESP] + 0x28).unwrap()]).take(count).collect()
    } else {
        let r = |i: usize| cpu.gpr[i] as u32;
        run.regs = Registers { eax: r(reg::EAX), ebx: r(reg::EBX), ecx: r(reg::ECX), edx: r(reg::EDX), esi: r(reg::ESI), edi: r(reg::EDI), ebp: r(reg::EBP), esp: r(reg::ESP) };
        (0..count as u64).map(|i| u64::from(run.read_u32(r(reg::ESP) + 4 + 4 * i as u32).unwrap())).collect()
    };
    let outcome = super::super::call(ctx, run, name, &args).unwrap_or_else(|| panic!("{name} not handled"));
    if let Some(code) = outcome.exit_code {
        return Some(code);
    }
    if let Some(regs) = run.resumed_full.take() {
        crate::kernel::x86guest::set_cpu_registers(cpu, &regs, true);
    } else if let Some(resume) = run.resumed.take() {
        if let Some([eax, ebx, ecx, edx, esi, edi]) = resume.regs {
            for (i, v) in [(reg::EAX, eax), (reg::EBX, ebx), (reg::ECX, ecx), (reg::EDX, edx), (reg::ESI, esi), (reg::EDI, edi)] {
                cpu.gpr[i] = v.into();
            }
        }
        cpu.gpr[reg::ESP] = resume.esp.into();
        cpu.gpr[reg::EBP] = resume.ebp.into();
        cpu.rip = resume.eip.into();
    } else if run.wide {
        let rsp = cpu.gpr[reg::ESP];
        cpu.gpr[reg::EAX] = outcome.wide.unwrap_or(u64::from(outcome.value));
        cpu.rip = run.read_u64_at(rsp).unwrap();
        cpu.gpr[reg::ESP] = rsp + 8;
    } else {
        let esp = cpu.gpr[reg::ESP] as u32;
        cpu.gpr[reg::EAX] = u64::from(outcome.value);
        cpu.rip = u64::from(run.read_u32(esp).unwrap());
        cpu.gpr[reg::ESP] = u64::from(esp + 4 + 4 * outcome.arg_count as u32);
    }
    None
}

// ── A tiny assembler ─────────────────────────────────────────────────

#[derive(Default)]
struct Asm(Vec<u8>);

impl Asm {
    fn b(mut self, bytes: &[u8]) -> Self {
        self.0.extend_from_slice(bytes);
        self
    }
    fn imm32(self, value: u32) -> Self {
        self.b(&value.to_le_bytes())
    }
    fn imm64(self, value: u64) -> Self {
        self.b(&value.to_le_bytes())
    }
    /// x64: mov rax, function; call rax.
    fn call64(self, name: &str) -> Self {
        self.b(&[0x48, 0xB8]).imm64(thunk(name)).b(&[0xFF, 0xD0])
    }
    /// x64: mov rax, `to`; jmp rax.
    fn jmp64(self, to: u64) -> Self {
        self.b(&[0x48, 0xB8]).imm64(to).b(&[0xFF, 0xE0])
    }
    /// x64: mov [r15 + offset], `reg` (rax 0, rcx 1, rbx 3, rsp 4).
    fn store64(self, offset: u8, reg: u8) -> Self {
        self.b(&[0x49, 0x89, 0x47 | reg << 3, offset])
    }
    /// x64: mov rcx, [r15 + offset].
    fn load_rcx(self, offset: u8) -> Self {
        self.b(&[0x49, 0x8B, 0x4F, offset])
    }
    /// x64: mov rax, gs:[at].
    fn gs_rax(self, at: u32) -> Self {
        self.b(&[0x65, 0x48, 0x8B, 0x04, 0x25]).imm32(at)
    }
    /// x86: mov eax, function; call eax.
    fn call32(self, name: &str) -> Self {
        self.b(&[0xB8]).imm32(thunk(name) as u32).b(&[0xFF, 0xD0])
    }
    /// x86: mov [edi + offset], `reg` (eax 0, ebx 3, esp 4, esi 6).
    fn store32(self, offset: u8, reg: u8) -> Self {
        self.b(&[0x89, 0x47 | reg << 3, offset])
    }
    /// x86: mov eax, fs:[at].
    fn fs_eax(self, at: u32) -> Self {
        self.b(&[0x64, 0xA1]).imm32(at)
    }
    fn done(self) -> Vec<u8> {
        self.0
    }
}

/// FLS slot 3's place in a 64-bit TEB.
const FLS3: u32 = crate::win32::native::TEB_TLS_SLOTS + 3 * 8;

/// The x64 program: the thread becomes a fiber, makes fiber B and
/// switches to it and back twice, then deletes it and becomes a thread
/// again. Its data block: 0 main fiber, 8 B, 0x10 RBX and 0x18 R12 after
/// the first switch back, 0x20 GetCurrentFiber then, 0x28 MXCSR then,
/// 0x30 IsThreadAFiber before ConvertFiberToThread, 0x38 its result,
/// 0x40 IsThreadAFiber after, 0x48 RSP at B's first instruction, 0x50 B's
/// RCX, 0x58 GetFiberData in B, 0x60 the MXCSR main sets, 0x64 B's first
/// MXCSR, 0x68 RBX in B after it is switched back to, 0x70 GetCurrentFiber
/// there, 0x78 FLS slot 3 in B, 0x7C (dword) FLS slot 3 in main after.
fn x64_program() -> Vec<(u64, Vec<u8>)> {
    let main = Asm::default()
        .b(&[0x48, 0x83, 0xEC, 0x28]) // sub rsp, 0x28
        .b(&[0x49, 0xBF]).imm64(DATA) // mov r15, DATA
        .b(&[0xB9]).imm32(0x1234) // mov ecx, 0x1234
        .call64("ConvertThreadToFiber")
        .store64(0x00, 0)
        .b(&[0x31, 0xC9]) // xor ecx, ecx
        .b(&[0x48, 0xBA]).imm64(FIBER_B) // mov rdx, FIBER_B
        .b(&[0x41, 0xB8]).imm32(0xB0) // mov r8d, 0xB0
        .call64("CreateFiber")
        .store64(0x08, 0)
        .b(&[0x48, 0xBB]).imm64(0x1111) // mov rbx, 0x1111
        .b(&[0x49, 0xBC]).imm64(0x2222) // mov r12, 0x2222
        .b(&[0x41, 0x0F, 0xAE, 0x57, 0x60]) // ldmxcsr [r15 + 0x60]
        .load_rcx(0x08)
        .call64("SwitchToFiber")
        .store64(0x10, 3)
        .b(&[0x4D, 0x89, 0x67, 0x18]) // mov [r15 + 0x18], r12
        .gs_rax(0x20)
        .store64(0x20, 0)
        .b(&[0x41, 0x0F, 0xAE, 0x5F, 0x28]) // stmxcsr [r15 + 0x28]
        .load_rcx(0x08)
        .call64("SwitchToFiber")
        .gs_rax(FLS3)
        .b(&[0x41, 0x89, 0x47, 0x7C]) // mov [r15 + 0x7C], eax
        .load_rcx(0x08)
        .call64("DeleteFiber")
        .call64("IsThreadAFiber")
        .store64(0x30, 0)
        .call64("ConvertFiberToThread")
        .store64(0x38, 0)
        .call64("IsThreadAFiber")
        .store64(0x40, 0)
        .jmp64(DONE)
        .done();
    let fiber_b = Asm::default()
        .b(&[0x49, 0xBF]).imm64(DATA) // mov r15, DATA
        .store64(0x48, 4)
        .b(&[0x48, 0x83, 0xEC, 0x28]) // sub rsp, 0x28
        .store64(0x50, 1)
        .gs_rax(0x20)
        .b(&[0x48, 0x8B, 0x00]) // mov rax, [rax]
        .store64(0x58, 0)
        .b(&[0x41, 0x0F, 0xAE, 0x5F, 0x64]) // stmxcsr [r15 + 0x64]
        .gs_rax(FLS3)
        .store64(0x78, 0)
        .b(&[0x65, 0x48, 0xC7, 0x04, 0x25]).imm32(FLS3).imm32(0xB2) // mov qword gs:[FLS3], 0xB2
        .b(&[0x48, 0xBB]).imm64(0x3333) // mov rbx, 0x3333
        .load_rcx(0x00)
        .call64("SwitchToFiber")
        .store64(0x68, 3)
        .gs_rax(0x20)
        .store64(0x70, 0)
        .load_rcx(0x00)
        .call64("SwitchToFiber")
        .b(&[0xCC])
        .done();
    let mut data = vec![0u8; 0x80];
    data[0x60..0x64].copy_from_slice(&0x3F80u32.to_le_bytes());
    vec![(MAIN, main), (FIBER_B, fiber_b), (DATA, data)]
}

fn windows(key: &str) -> String {
    WINDOWS
        .lines()
        .find_map(|line| line.strip_prefix(&format!("x64 fiber {key}: ")))
        .unwrap_or_else(|| panic!("no {key}"))
        .to_string()
}

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let at = line.find(&format!("{name} ")).unwrap_or_else(|| panic!("no {name} in {line}")) + name.len() + 1;
    line[at..].split(' ').next().unwrap()
}

#[test]
fn an_x64_program_switches_between_its_fibers() {
    let ctx = process(true);
    fls_allocated(&ctx, 3, FLS_CALLBACK);
    let mut ran = run(&ctx, true, &{
        let mut code = x64_program();
        code.push((u64::from(TEB) + u64::from(FLS3), 0xA1u64.to_le_bytes().to_vec()));
        code
    });
    assert_eq!(ran.exit, None, "it ran to its end");
    let (main, b) = (ran.q(0x00), ran.q(0x08));
    assert!(main != 0 && b != 0 && main != b);
    // Windows: "convert: ... fiberdata 0x1234 first-field 0x1234".
    assert_eq!(field(&windows("convert"), "fiberdata"), "0x1234");
    assert_eq!(ran.run.read_u64_at(main), Some(0x1234), "the main fiber's FiberData");
    // In B: its parameter, GetFiberData, its return slot at rsp % 16 == 8
    // ("b-start: param 0xb0 fiberdata==param 1 ... ret-slot%16 8").
    let start = windows("b-start");
    assert_eq!(field(&start, "ret-slot%16"), "8");
    assert_eq!(ran.q(0x50), 0xB0);
    assert_eq!(ran.q(0x58), 0xB0);
    assert_eq!(ran.q(0x48) % 16, 8);
    // Each fiber's own registers: main's RBX and R12 through B's 0x3333.
    assert_eq!((ran.q(0x10), ran.q(0x18)), (0x1111, 0x2222));
    assert_eq!(ran.q(0x68), 0x3333);
    assert_eq!(ran.q(0x20), main, "GetCurrentFiber back in main");
    assert_eq!(ran.q(0x70), b, "GetCurrentFiber in B");
    // MXCSR: B's starts at 0x1F80, main keeps its 0x3F80 ("b-mxcsr:
    // 0x1f80", "back-in-main: ... mxcsr 0x3f80").
    assert_eq!(format!("{:#x}", ran.d(0x64)), windows("b-mxcsr"));
    assert_eq!(format!("{:#x}", ran.d(0x28)), field(&windows("back-in-main"), "mxcsr"));
    // Fiber-local storage: B's slot starts empty, main's keeps 0xA1, and
    // deleting B calls the callback with B's 0xB2 ("b-fls: get 0x0",
    // "fls-callback: value 0xb2").
    assert_eq!(format!("{:#x}", ran.d(0x78)), field(&windows("b-fls"), "get"));
    assert_eq!(format!("{:#x}", ran.d(0x7C)), field(&windows("back-in-main"), "fls"));
    assert_eq!(ran.run.guest_calls, vec![(FLS_CALLBACK, vec![0xB2])]);
    assert_eq!(field(&windows("fls-callback"), "value"), "0xb2");
    // IsThreadAFiber, ConvertFiberToThread, IsThreadAFiber.
    assert_eq!((ran.q(0x30), ran.q(0x38), ran.q(0x40)), (1, 1, 0));
    let fiber_data = ran.run.read_u64_at(u64::from(TEB) + 0x20).unwrap();
    assert_eq!(format!("{fiber_data:#x}"), field(&windows("main-after-back"), "fiberdata"));
}

#[test]
fn a_fibers_routine_that_returns_ends_its_thread_with_0() {
    // "routine-returns-7: thread exit 0x0": the routine's RAX is not the
    // thread's exit code.
    assert_eq!(field(&windows("routine-returns-7"), "exit"), "0x0");
    let ctx = process(true);
    let main = Asm::default()
        .b(&[0x48, 0x83, 0xEC, 0x28]) // sub rsp, 0x28
        .b(&[0x31, 0xC9]) // xor ecx, ecx
        .call64("ConvertThreadToFiber")
        .b(&[0x31, 0xC9]) // xor ecx, ecx
        .b(&[0x48, 0xBA]).imm64(RETURNS) // mov rdx, RETURNS
        .b(&[0x45, 0x31, 0xC0]) // xor r8d, r8d
        .call64("CreateFiber")
        .b(&[0x48, 0x89, 0xC1]) // mov rcx, rax
        .call64("SwitchToFiber")
        .jmp64(DONE)
        .done();
    let returns = Asm::default().b(&[0xB8]).imm32(7).b(&[0xC3]).done(); // mov eax, 7; ret
    let ran = run(&ctx, true, &[(MAIN, main), (RETURNS, returns)]);
    assert_eq!(ran.exit, Some(0));
}

#[test]
fn deleting_the_running_fiber_ends_its_thread_with_1() {
    assert_eq!(field(&windows("delete-current"), "exit"), "0x1");
    let ctx = process(true);
    let main = Asm::default()
        .b(&[0x48, 0x83, 0xEC, 0x28]) // sub rsp, 0x28
        .b(&[0x31, 0xC9]) // xor ecx, ecx
        .call64("ConvertThreadToFiber")
        .b(&[0x48, 0x89, 0xC1]) // mov rcx, rax
        .call64("DeleteFiber")
        .jmp64(DONE)
        .done();
    let ran = run(&ctx, true, &[(MAIN, main)]);
    assert_eq!(ran.exit, Some(1));
}

/// The x86 program: data 0 main, 4 B, 8 EBX and 0xC ESI back in main,
/// 0x10 GetCurrentFiber then, 0x14 ExceptionList then, 0x18
/// ConvertFiberToThread's result, 0x1C ESP at B's first instruction, 0x20
/// B's parameter, 0x24 GetFiberData in B, 0x28 B's ExceptionList, 0x2C
/// EBX in B after it is switched back to, 0x30 main's MXCSR, 0x34 B's
/// MXCSR, 0x38 B's new MXCSR, 0x3C MXCSR back in main.
fn x86_program() -> Vec<(u64, Vec<u8>)> {
    let main = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
        .b(&[0x68]).imm32(0x1234) // push 0x1234
        .call32("ConvertThreadToFiber")
        .store32(0x00, 0)
        .b(&[0x68]).imm32(0xB0) // push 0xB0
        .b(&[0x68]).imm32(FIBER_B as u32) // push FIBER_B
        .b(&[0x6A, 0x00]) // push 0
        .call32("CreateFiber")
        .store32(0x04, 0)
        .b(&[0xBB]).imm32(0x1111) // mov ebx, 0x1111
        .b(&[0xBE]).imm32(0x2222) // mov esi, 0x2222
        .b(&[0x0F, 0xAE, 0x57, 0x30]) // ldmxcsr [edi + 0x30] (0x3F80)
        .b(&[0xFF, 0x77, 0x04]) // push dword [edi + 4]
        .call32("SwitchToFiber")
        .store32(0x08, 3)
        .store32(0x0C, 6)
        .fs_eax(0x10)
        .store32(0x10, 0)
        .fs_eax(0)
        .store32(0x14, 0)
        .b(&[0x0F, 0xAE, 0x5F, 0x3C]) // stmxcsr [edi + 0x3C]
        .b(&[0xFF, 0x77, 0x04]) // push dword [edi + 4]
        .call32("SwitchToFiber")
        .b(&[0xFF, 0x77, 0x04]) // push dword [edi + 4]
        .call32("DeleteFiber")
        .call32("ConvertFiberToThread")
        .store32(0x18, 0)
        .b(&[0xB8]).imm32(DONE as u32).b(&[0xFF, 0xE0]) // jmp DONE
        .done();
    let fiber_b = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
        .store32(0x1C, 4)
        .b(&[0x8B, 0x44, 0x24, 0x04]) // mov eax, [esp + 4]
        .store32(0x20, 0)
        .fs_eax(0x10)
        .b(&[0x8B, 0x00]) // mov eax, [eax]
        .store32(0x24, 0)
        .fs_eax(0)
        .store32(0x28, 0)
        .b(&[0x0F, 0xAE, 0x5F, 0x34]) // stmxcsr [edi + 0x34]
        .b(&[0x0F, 0xAE, 0x57, 0x38]) // ldmxcsr [edi + 0x38] (0x5F80)
        .b(&[0xBB]).imm32(0x3333) // mov ebx, 0x3333
        .b(&[0xFF, 0x37]) // push dword [edi]
        .call32("SwitchToFiber")
        .store32(0x2C, 3)
        .b(&[0xFF, 0x37]) // push dword [edi]
        .call32("SwitchToFiber")
        .b(&[0xCC])
        .done();
    let mut data = vec![0u8; 0x40];
    data[0x30..0x34].copy_from_slice(&0x3F80u32.to_le_bytes());
    data[0x38..0x3C].copy_from_slice(&0x5F80u32.to_le_bytes());
    vec![(MAIN, main), (FIBER_B, fiber_b), (DATA, data)]
}

#[test]
fn an_x86_program_switches_between_its_fibers() {
    let ctx = process(false);
    let mut ran = run(&ctx, false, &x86_program());
    assert_eq!(ran.exit, None, "it ran to its end");
    let (main, b) = (ran.d(0x00), ran.d(0x04));
    assert!(main != 0 && b != 0 && main != b);
    assert_eq!((ran.d(0x20), ran.d(0x24)), (0xB0, 0xB0), "B's parameter and GetFiberData");
    assert_eq!((ran.d(0x08), ran.d(0x0C)), (0x1111, 0x2222));
    assert_eq!(ran.d(0x2C), 0x3333);
    assert_eq!(ran.d(0x10), main);
    // Each fiber's exception chain: main's frame, B's the chain's end.
    assert_eq!(ran.d(0x14), 0x0DFF_F000);
    assert_eq!(ran.d(0x28), u32::MAX);
    assert_eq!(ran.d(0x18), 1);
    // Without FIBER_FLAG_FLOAT_SWITCH, x86 fibers share MXCSR ("x86 fiber
    // b-mxcsr: 0x3f80", "x86 fiber back-in-main: ... mxcsr 0x5f80").
    assert_eq!(format!("{:#x}", ran.d(0x34) & 0xFFC0), windows_prefixed("x86 fiber b-mxcsr: "));
    assert_eq!(format!("{:#x}", ran.d(0x3C) & 0xFFC0), field(&windows_prefixed("x86 fiber back-in-main: "), "mxcsr"));
    // B's stack: its return address (where the thread ends) at [esp].
    let esp = ran.d(0x1C);
    let returned = crate::win32::kernel32::dynamic_thunk(&ctx, "KERNEL32.dll", RETURNED).unwrap();
    assert_eq!(ran.run.read_u32(esp), Some(returned));
}

fn windows_prefixed(prefix: &str) -> String {
    WINDOWS
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("no {prefix}"))
        .to_string()
}

/// `fib2152.c`'s x86 `fiber_float` cases (`testdata/fib2152-windows.txt`):
/// with ConvertThreadToFiber (no FIBER_FLAG_FLOAT_SWITCH on main), a fiber
/// made with flags 0 inherits main's MXCSR (0x3F80) and x87 control word,
/// whereas one made with FIBER_FLAG_FLOAT_SWITCH starts with MXCSR 0x1F80
/// and FCW 0x027F; switching back to the flags-0 main leaves the child's
/// MXCSR (0x5F80) on the CPU, and switching into the FIBER_FLAG_FLOAT_SWITCH
/// child again restores the child's saved FP state (#2184).
#[test]
fn x86_fib2152_float_cases_match_windows() {
    const FLOAT_CHILD: u64 = 0x0040_2800;
    let mut init = vec![0u8; 0x80];
    init[0x00..0x04].copy_from_slice(&0x3F80u32.to_le_bytes()); // main MXCSR (_RC_DOWN)
    init[0x04..0x08].copy_from_slice(&0x5F80u32.to_le_bytes()); // child MXCSR (_RC_UP)
    init[0x08..0x0C].copy_from_slice(&0x7F80u32.to_le_bytes()); // main second MXCSR (_RC_CHOP)
    init[0x0C..0x0E].copy_from_slice(&0x067Fu16.to_le_bytes()); // main FCW (_RC_DOWN)
    init[0x0E..0x10].copy_from_slice(&0x0A7Fu16.to_le_bytes()); // child FCW (_RC_UP)

    let main = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
        .b(&[0x68]).imm32(0x1234) // push 0x1234
        .call32("ConvertThreadToFiber")
        .store32(0x10, 0) // [0x10] = main fiber (flags 0)
        // Case 1: flags == 0.
        .b(&[0x0F, 0xAE, 0x57, 0x00]) // ldmxcsr [edi + 0x00] (0x3F80)
        .b(&[0xD9, 0x6F, 0x0C]) // fldcw [edi + 0x0C] (0x067F)
        .b(&[0x6A, 0x00]) // push 0 (param)
        .b(&[0x68]).imm32(FLOAT_CHILD as u32) // push FLOAT_CHILD
        .b(&[0x6A, 0x00]) // push 0 (flags == 0)
        .b(&[0x6A, 0x00]) // push 0 (reserve)
        .b(&[0x6A, 0x00]) // push 0 (commit)
        .call32("CreateFiberEx")
        .store32(0x14, 0)
        .b(&[0xFF, 0x77, 0x14]) // push dword [edi + 0x14]
        .call32("SwitchToFiber")
        .b(&[0x0F, 0xAE, 0x5F, 0x20]) // stmxcsr [edi + 0x20] (float-back flags 0)
        .b(&[0xD9, 0x7F, 0x24]) // fnstcw [edi + 0x24] (x87-back flags 0)
        .b(&[0xFF, 0x77, 0x14]) // push dword [edi + 0x14]
        .call32("DeleteFiber")
        // Case 2: flags == FIBER_FLAG_FLOAT_SWITCH (1).
        .b(&[0x0F, 0xAE, 0x57, 0x00]) // ldmxcsr [edi + 0x00] (0x3F80)
        .b(&[0xD9, 0x6F, 0x0C]) // fldcw [edi + 0x0C] (0x067F)
        .b(&[0x6A, 0x01]) // push 1 (param)
        .b(&[0x68]).imm32(FLOAT_CHILD as u32) // push FLOAT_CHILD
        .b(&[0x6A, 0x01]) // push FIBER_FLAG_FLOAT_SWITCH
        .b(&[0x6A, 0x00]) // push 0 (reserve)
        .b(&[0x6A, 0x00]) // push 0 (commit)
        .call32("CreateFiberEx")
        .store32(0x18, 0)
        .b(&[0xFF, 0x77, 0x18]) // push dword [edi + 0x18]
        .call32("SwitchToFiber")
        .b(&[0x0F, 0xAE, 0x5F, 0x30]) // stmxcsr [edi + 0x30] (float-back flags 1)
        .b(&[0xD9, 0x7F, 0x34]) // fnstcw [edi + 0x34]
        // Change main's MXCSR and FCW, then switch back into child (flags 1)
        // to verify child kept its own 0x5F80 / 0x0A7F.
        .b(&[0x0F, 0xAE, 0x57, 0x08]) // ldmxcsr [edi + 0x08] (0x7F80)
        .b(&[0xD9, 0x6F, 0x0C]) // fldcw [edi + 0x0C] (0x067F)
        .b(&[0xFF, 0x77, 0x18]) // push dword [edi + 0x18]
        .call32("SwitchToFiber")
        .b(&[0xFF, 0x77, 0x18]) // push dword [edi + 0x18]
        .call32("DeleteFiber")
        .b(&[0xB8]).imm32(DONE as u32).b(&[0xFF, 0xE0])
        .done();

    // FLOAT_CHILD(param): stores starting MXCSR/FCW at +0x40 (param 0) or
    // +0x50 (param 1); sets MXCSR to 0x5F80 (and for param 1 FCW to 0x0A7F)
    // and switches back to main. On a second entry (param 1), stores its
    // resumed MXCSR/FCW at +0x60 and switches back to main.
    let child = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
        .b(&[0x8B, 0x44, 0x24, 0x04]) // mov eax, [esp + 4] (param: 0 or 1)
        .b(&[0xC1, 0xE0, 0x04]) // shl eax, 4 (0x00 or 0x10)
        .b(&[0x0F, 0xAE, 0x5C, 0x07, 0x40]) // stmxcsr [edi + eax + 0x40]
        .b(&[0xD9, 0x7C, 0x07, 0x44]) // fnstcw [edi + eax + 0x44]
        .b(&[0x0F, 0xAE, 0x57, 0x04]) // ldmxcsr [edi + 0x04] (0x5F80)
        .b(&[0x85, 0xC0]) // test eax, eax
        .b(&[0x74, 0x03]) // jz +3 (leave FCW alone when flags == 0, as fib2152.c's fiber_float does)
        .b(&[0xD9, 0x6F, 0x0E]) // fldcw [edi + 0x0E] (0x0A7F)
        .b(&[0xFF, 0x77, 0x10]) // push dword [edi + 0x10] (main)
        .call32("SwitchToFiber")
        // Second entry into the FIBER_FLAG_FLOAT_SWITCH child:
        .b(&[0x0F, 0xAE, 0x5F, 0x60]) // stmxcsr [edi + 0x60]
        .b(&[0xD9, 0x7F, 0x64]) // fnstcw [edi + 0x64]
        .b(&[0xFF, 0x77, 0x10]) // push dword [edi + 0x10] (main)
        .call32("SwitchToFiber")
        .b(&[0xCC])
        .done();

    let ctx = process(false);
    let mut ran = run(&ctx, false, &[(MAIN, main), (FLOAT_CHILD, child), (DATA, init)]);
    assert_eq!(ran.exit, None);
    // Windows:
    //   x86 fiber float-start: flags 0 mxcsr 0x3f80
    //   x86 fiber float-back: flags 0 mxcsr 0x5f80
    //   x86 fiber x87-back: flags 0 rc 0x300
    assert_eq!(format!("mxcsr {:#x}", ran.d(0x40) & 0xFFC0), windows_prefixed("x86 fiber float-start: flags 0 "));
    assert_eq!(ran.d(0x44) as u16, 0x067F, "flags 0 child inherits main's x87 FCW");
    assert_eq!(format!("mxcsr {:#x}", ran.d(0x20) & 0xFFC0), windows_prefixed("x86 fiber float-back: flags 0 "));
    assert_eq!(ran.d(0x24) as u16, 0x067F, "flags 0 back in main keeps x87 _RC_DOWN");
    assert_eq!(windows_prefixed("x86 fiber x87-back: flags 0 "), "rc 0x300");

    // Windows:
    //   x86 fiber float-start: flags 1 mxcsr 0x1f80
    //   x86 fiber float-back: flags 1 mxcsr 0x5f80
    assert_eq!(format!("mxcsr {:#x}", ran.d(0x50) & 0xFFC0), windows_prefixed("x86 fiber float-start: flags 1 "));
    assert_eq!(ran.d(0x54) as u16, 0x027F, "FIBER_FLAG_FLOAT_SWITCH child starts with Windows' FCW 0x027F");
    assert_eq!(format!("mxcsr {:#x}", ran.d(0x30) & 0xFFC0), windows_prefixed("x86 fiber float-back: flags 1 "));
    assert_eq!(ran.d(0x34) as u16, 0x0A7F, "flags 0 main is not restored on switch back");
    // Switching back into the FIBER_FLAG_FLOAT_SWITCH child restores its saved FP state.
    assert_eq!(ran.d(0x60) & 0xFFC0, 0x5F80);
    assert_eq!(ran.d(0x64) as u16, 0x0A7F);
}

/// When both the main fiber (ConvertThreadToFiberEx) and a child fiber
/// (CreateFiberEx) are made with FIBER_FLAG_FLOAT_SWITCH on x86, each keeps
/// its own MXCSR, x87 control word and register stack, and XMM registers
/// across switches; and switching from that main fiber to a flags-0 fiber
/// and back still restores main's floating-point state (#2184).
#[test]
fn an_x86_fiber_with_float_switch_keeps_its_own_x87_and_sse_state() {
    const CHILD_FLOAT: u64 = 0x0040_2400;
    const CHILD_PLAIN: u64 = 0x0040_2800;
    let mut init = vec![0u8; 0x100];
    init[0x00..0x04].copy_from_slice(&0x3F80u32.to_le_bytes()); // main MXCSR
    init[0x04..0x08].copy_from_slice(&0x5F80u32.to_le_bytes()); // float child MXCSR
    init[0x08..0x0C].copy_from_slice(&0x7F80u32.to_le_bytes()); // plain child MXCSR
    init[0x0C..0x0E].copy_from_slice(&0x067Fu16.to_le_bytes()); // main FCW
    init[0x0E..0x10].copy_from_slice(&0x0A7Fu16.to_le_bytes()); // float child FCW
    init[0x10..0x12].copy_from_slice(&0x0E7Fu16.to_le_bytes()); // plain child FCW
    init[0x18..0x20].copy_from_slice(&2.5f64.to_bits().to_le_bytes()); // main ST0
    init[0x20..0x28].copy_from_slice(&7.25f64.to_bits().to_le_bytes()); // child ST0
    let main_xmm: u128 = 0x1122_3344_5566_7788_99AA_BBCC_DDEE_FF00;
    let child_xmm: u128 = 0xCAFE_BABE_DEAD_BEEF_0123_4567_89AB_CDEF;
    init[0x30..0x40].copy_from_slice(&main_xmm.to_le_bytes());
    init[0x40..0x50].copy_from_slice(&child_xmm.to_le_bytes());

    let main = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
        // ConvertThreadToFiberEx(0x1234, FIBER_FLAG_FLOAT_SWITCH)
        .b(&[0x6A, 0x01]) // push FIBER_FLAG_FLOAT_SWITCH
        .b(&[0x68]).imm32(0x1234) // push 0x1234
        .call32("ConvertThreadToFiberEx")
        .store32(0x50, 0) // [0x50] = main
        // CreateFiberEx(0, 0, FIBER_FLAG_FLOAT_SWITCH, CHILD_FLOAT, 0)
        .b(&[0x6A, 0x00])
        .b(&[0x68]).imm32(CHILD_FLOAT as u32)
        .b(&[0x6A, 0x01]) // FIBER_FLAG_FLOAT_SWITCH
        .b(&[0x6A, 0x00])
        .b(&[0x6A, 0x00])
        .call32("CreateFiberEx")
        .store32(0x54, 0) // [0x54] = float child
        // Set main's MXCSR, FCW, ST0 (2.5) and XMM2.
        .b(&[0x0F, 0xAE, 0x57, 0x00]) // ldmxcsr [edi + 0x00]
        .b(&[0xD9, 0x6F, 0x0C]) // fldcw [edi + 0x0C]
        .b(&[0xDD, 0x47, 0x18]) // fld qword [edi + 0x18]
        .b(&[0x0F, 0x10, 0x57, 0x30]) // movups xmm2, [edi + 0x30]
        .b(&[0xBB]).imm32(0x1111) // mov ebx, 0x1111
        .b(&[0xFF, 0x77, 0x54]) // push [edi + 0x54]
        .call32("SwitchToFiber")
        // Back in main after first switch: check MXCSR, FCW, XMM2, EBX; keep ST0 for second round or pop after.
        .b(&[0x0F, 0xAE, 0x5F, 0x60]) // stmxcsr [edi + 0x60]
        .b(&[0xD9, 0x7F, 0x64]) // fnstcw [edi + 0x64]
        .b(&[0x0F, 0x11, 0x57, 0x70]) // movups [edi + 0x70], xmm2
        .store32(0x68, 3) // [0x68] = ebx
        // Switch back to float child a second time.
        .b(&[0xFF, 0x77, 0x54]) // push [edi + 0x54]
        .call32("SwitchToFiber")
        // Pop main's ST0 into [0xD8].
        .b(&[0xDD, 0x9F]).imm32(0xD8) // fstp qword [edi + 0xD8]
        // Now create a plain (flags 0) fiber, switch to it (it clobbers MXCSR & FCW), and back to main.
        .b(&[0x6A, 0x00])
        .b(&[0x68]).imm32(CHILD_PLAIN as u32)
        .b(&[0x6A, 0x00])
        .call32("CreateFiber")
        .store32(0x58, 0)
        .b(&[0xFF, 0x77, 0x58]) // push [edi + 0x58]
        .call32("SwitchToFiber")
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0xC0) // stmxcsr [edi + 0xC0]
        .b(&[0xD9, 0xBF]).imm32(0xC4) // fnstcw [edi + 0xC4]
        .b(&[0xFF, 0x77, 0x58])
        .call32("DeleteFiber")
        .b(&[0xFF, 0x77, 0x54])
        .call32("DeleteFiber")
        .call32("ConvertFiberToThread")
        .b(&[0xB8]).imm32(DONE as u32).b(&[0xFF, 0xE0])
        .done();

    let float_child = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
        // Initial state in float child: MXCSR, FCW, FSW (fnstsw ax), XMM2.
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0x80) // stmxcsr [edi + 0x80]
        .b(&[0xD9, 0xBF]).imm32(0x84) // fnstcw [edi + 0x84]
        .b(&[0xDF, 0xE0]) // fnstsw ax
        .b(&[0x89, 0x87]).imm32(0x88) // mov [edi + 0x88], eax
        .b(&[0x0F, 0x11, 0x97]).imm32(0x90) // movups [edi + 0x90], xmm2
        // Modify MXCSR, FCW, push 7.25 onto ST0, set XMM2, EBX = 0x3333.
        .b(&[0x0F, 0xAE, 0x57, 0x04]) // ldmxcsr [edi + 0x04] (0x5F80)
        .b(&[0xD9, 0x6F, 0x0E]) // fldcw [edi + 0x0E] (0x0A7F)
        .b(&[0xDD, 0x47, 0x20]) // fld qword [edi + 0x20] (7.25)
        .b(&[0x0F, 0x10, 0x57, 0x40]) // movups xmm2, [edi + 0x40]
        .b(&[0xBB]).imm32(0x3333) // mov ebx, 0x3333
        .b(&[0xFF, 0x77, 0x50]) // push [edi + 0x50] (main)
        .call32("SwitchToFiber")
        // Second entry: verify MXCSR, FCW, ST0, XMM2, EBX were all preserved for float child.
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0xA0) // stmxcsr [edi + 0xA0]
        .b(&[0xD9, 0xBF]).imm32(0xA4) // fnstcw [edi + 0xA4]
        .b(&[0xDD, 0x9F]).imm32(0xA8) // fstp qword [edi + 0xA8]
        .b(&[0x0F, 0x11, 0x97]).imm32(0xB0) // movups [edi + 0xB0], xmm2
        .b(&[0x89, 0x9F]).imm32(0xCC) // mov [edi + 0xCC], ebx
        .b(&[0xFF, 0x77, 0x50]) // push [edi + 0x50] (main)
        .call32("SwitchToFiber")
        .b(&[0xCC])
        .done();

    let plain_child = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32) // mov edi, DATA
        .b(&[0x0F, 0xAE, 0x9F]).imm32(0xD0) // stmxcsr [edi + 0xD0] (inherits main's 0x3F80)
        .b(&[0xD9, 0xBF]).imm32(0xD4) // fnstcw [edi + 0xD4] (inherits main's 0x067F)
        .b(&[0x0F, 0xAE, 0x57, 0x08]) // ldmxcsr [edi + 0x08] (0x7F80)
        .b(&[0xD9, 0x6F, 0x10]) // fldcw [edi + 0x10] (0x0E7F)
        .b(&[0xFF, 0x77, 0x50]) // push [edi + 0x50] (main)
        .call32("SwitchToFiber")
        .b(&[0xCC])
        .done();

    let ctx = process(false);
    let mut ran = run(&ctx, false, &[(MAIN, main), (CHILD_FLOAT, float_child), (CHILD_PLAIN, plain_child), (DATA, init)]);
    assert_eq!(ran.exit, None);
    let u128_at = |ran: &mut Ran, off: u64| u128::from_le_bytes(ran.run.read_bytes_at(DATA + off, 16).unwrap().try_into().unwrap());

    // Float child started with clean FP state (MXCSR 0x1F80, FCW 0x027F, FSW 0, XMM2 0).
    assert_eq!(ran.d(0x80), 0x1F80, "initial MXCSR in FIBER_FLAG_FLOAT_SWITCH child");
    assert_eq!(ran.d(0x84) as u16, 0x027F, "initial FCW in FIBER_FLAG_FLOAT_SWITCH child");
    assert_eq!(ran.d(0x88) as u16, 0, "initial FSW in FIBER_FLAG_FLOAT_SWITCH child");
    assert_eq!(u128_at(&mut ran, 0x90), 0, "initial XMM2 in FIBER_FLAG_FLOAT_SWITCH child");

    // Main fiber's FP and integer state restored when switching back from float child.
    assert_eq!(ran.d(0x60), 0x3F80, "main MXCSR restored");
    assert_eq!(ran.d(0x64) as u16, 0x067F, "main FCW restored");
    assert_eq!(ran.d(0x68), 0x1111, "main EBX restored");
    assert_eq!(u128_at(&mut ran, 0x70), main_xmm, "main XMM2 restored");
    assert_eq!(f64::from_bits(ran.q(0xD8)), 2.5, "main ST0 restored");

    // Float child's FP and integer state restored on second switch into it.
    assert_eq!(ran.d(0xA0), 0x5F80, "child MXCSR restored");
    assert_eq!(ran.d(0xA4) as u16, 0x0A7F, "child FCW restored");
    assert_eq!(f64::from_bits(ran.q(0xA8)), 7.25, "child ST0 restored");
    assert_eq!(u128_at(&mut ran, 0xB0), child_xmm, "child XMM2 restored");
    assert_eq!(ran.d(0xCC), 0x3333, "child EBX restored");

    // Plain (flags 0) child inherited main's MXCSR & FCW, and switching back to
    // FIBER_FLAG_FLOAT_SWITCH main restored main's MXCSR & FCW.
    assert_eq!(ran.d(0xD0), 0x3F80, "flags-0 child inherited main's MXCSR");
    assert_eq!(ran.d(0xD4) as u16, 0x067F, "flags-0 child inherited main's FCW");
    assert_eq!(ran.d(0xC0), 0x3F80, "main MXCSR restored after flags-0 child clobbered it");
    assert_eq!(ran.d(0xC4) as u16, 0x067F, "main FCW restored after flags-0 child clobbered it");
}

#[test]
fn a_float_switch_fiber_keeps_an_all_zero_fcw_and_works_without_full_registers() {
    // 1. Even an all-zero x87 state (FCW 0, FSW 0, empty stack) in a
    // FIBER_FLAG_FLOAT_SWITCH fiber is restored over another fiber's 0x0A7F.
    const CHILD: u64 = 0x0040_2400;
    let mut init = vec![0u8; 0x40];
    init[0x00..0x02].copy_from_slice(&0x0000u16.to_le_bytes());
    init[0x02..0x04].copy_from_slice(&0x0A7Fu16.to_le_bytes());
    let main = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32)
        .b(&[0x6A, 0x01])
        .b(&[0x6A, 0x00])
        .call32("ConvertThreadToFiberEx")
        .store32(0x10, 0)
        .b(&[0x6A, 0x00])
        .b(&[0x68]).imm32(CHILD as u32)
        .b(&[0x6A, 0x01])
        .b(&[0x6A, 0x00])
        .b(&[0x6A, 0x00])
        .call32("CreateFiberEx")
        .store32(0x14, 0)
        .b(&[0xD9, 0x6F, 0x00]) // fldcw [edi] (0x0000)
        .b(&[0xFF, 0x77, 0x14])
        .call32("SwitchToFiber")
        .b(&[0xD9, 0x7F, 0x20]) // fnstcw [edi + 0x20]
        .b(&[0xFF, 0x77, 0x14])
        .call32("DeleteFiber")
        .b(&[0xB8]).imm32(DONE as u32).b(&[0xFF, 0xE0])
        .done();
    let child = Asm::default()
        .b(&[0xBF]).imm32(DATA as u32)
        .b(&[0xD9, 0x6F, 0x02]) // fldcw [edi + 2] (0x0A7F)
        .b(&[0xFF, 0x77, 0x10])
        .call32("SwitchToFiber")
        .b(&[0xCC])
        .done();
    let ctx = process(false);
    let mut ran = run(&ctx, false, &[(MAIN, main), (CHILD, child), (DATA, init)]);
    assert_eq!(ran.exit, None);
    assert_eq!(ran.d(0x20) as u16, 0x0000);

    // 2. A minimal 32-bit GuestMemory without `full_registers` still switches
    // a FIBER_FLAG_FLOAT_SWITCH fiber cleanly with Windows' default FP words.
    struct Minimal {
        memory: Sparse,
        regs: Registers,
        resumed_full: Option<FullRegisters>,
        next_region: u32,
    }
    impl GuestMemory for Minimal {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn current_tib(&self) -> u32 {
            TEB
        }
        fn registers(&mut self) -> Option<Registers> {
            Some(self.regs)
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed_full = Some(registers);
        }
        fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
            let at = self.next_region;
            self.next_region += (size + 0xFFFF) & !0xFFFF;
            Some(at)
        }
    }
    let ctx = process(false);
    let mut m = Minimal {
        memory: Sparse::new(4),
        regs: Registers { esp: 0x0DFE_FF00, ebx: 0x7777, ..Registers::default() },
        resumed_full: None,
        next_region: 0x3000_0000,
    };
    m.write_u32(0x0DFE_FF00, 0x0040_1234).unwrap();
    let main_fib = super::super::call(&ctx, &mut m, "ConvertThreadToFiberEx", &[0, 1]).unwrap().value;
    let child_fib = super::super::call(&ctx, &mut m, "CreateFiberEx", &[0, 0, 1, CHILD, 9]).unwrap().value;
    super::super::call(&ctx, &mut m, "SwitchToFiber", &[u64::from(child_fib)]).unwrap();
    let to_child = m.resumed_full.take().expect("resumed child with full registers");
    assert_eq!((to_child.rip, to_child.mxcsr, &to_child.x87_image()[..2]), (CHILD, 0x1F80, &0x027Fu16.to_le_bytes()[..]));
    super::super::call(&ctx, &mut m, "SwitchToFiber", &[u64::from(main_fib)]).unwrap();
    let to_main = m.resumed_full.take().expect("resumed main with full registers");
    assert_eq!((to_main.rip, to_main.gpr[4], to_main.gpr[3], to_main.mxcsr), (0x0040_1234, 0x0DFE_FF08, 0x7777, 0x1F80));
}

#[test]
fn fibers_refuse_what_windows_refuses() {
    // (A fiber's stack is a region of its own: `Calls` maps them.)
    let (ctx, low) = crate::win32::nt6::testing::x64();
    let mut m = crate::win32::nt6::testing::Calls::new(low);
    let call = |ctx: &ApiContext, m: &mut crate::win32::nt6::testing::Calls, name: &str, args: &[u64]| super::super::call(ctx, m, name, args).unwrap().wide.unwrap();
    let error = |ctx: &ApiContext| ctx.shared.borrow().last_error;
    let line = |key: &str| windows(key);
    // "convert-ex-flags2: ret null err 87", flags 0x10 the same.
    assert_eq!(call(&ctx, &mut m, "ConvertThreadToFiberEx", &[0x77, 2]), 0);
    assert_eq!(error(&ctx).to_string(), field(&line("convert-ex-flags2"), "err"));
    assert_eq!(call(&ctx, &mut m, "ConvertThreadToFiberEx", &[0x77, 0x10]), 0);
    // "convert-again: ret null err 1280".
    let fiber = call(&ctx, &mut m, "ConvertThreadToFiberEx", &[0x77, FIBER_FLAG_FLOAT_SWITCH as u64]);
    assert_ne!(fiber, 0);
    assert_eq!(call(&ctx, &mut m, "ConvertThreadToFiber", &[0x99]), 0);
    assert_eq!(error(&ctx).to_string(), field(&line("convert-again"), "err"));
    // "create-ex-flags2: ret null err 87"; a NULL routine is made.
    assert_eq!(call(&ctx, &mut m, "CreateFiberEx", &[0, 0, 2, MAIN, 0]), 0);
    assert_eq!(error(&ctx).to_string(), field(&line("create-ex-flags2"), "err"));
    let made = call(&ctx, &mut m, "CreateFiber", &[0, 0, 5]);
    assert_ne!(made, 0);
    assert_eq!(m.read_u64_at(made), Some(5), "first-field 0x5");
    assert_eq!(call(&ctx, &mut m, "ConvertFiberToThread", &[]), 1);
    assert_eq!(call(&ctx, &mut m, "IsThreadAFiber", &[]), 0);
    assert_eq!(call(&ctx, &mut m, "ConvertFiberToThread", &[]), 0, "no fiber");
    // "convert-back-not-fiber: ret 0 err 1281" (ERROR_ALREADY_THREAD).
    assert_eq!(error(&ctx).to_string(), field(&line("convert-back-not-fiber"), "err"));
}

/// CreateFiberEx(commit, reserve) in programs whose headers ask for other
/// stacks than the linkers' (#2587): the reserve, in the fiber's own
/// fields (its stack's base less its allocation's).
#[test]
fn a_new_fibers_stack_is_what_the_programs_header_reserves() {
    const KEPT: &str = include_str!("../../../../otw-kernel/src/testdata/stack2587-windows.txt");
    let hex = |text: &str| u64::from_str_radix(text, 16).unwrap();
    let mut seen = 0;
    for line in KEPT.lines().filter_map(|line| line.strip_prefix("CreateFiberEx ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let [commit, reserve, "in", most, first, "->", size] = words[..] else { panic!("{line}") };
        let header = Header { reserve: hex(most), commit: hex(first) };
        assert_eq!(stack_sizes(header, hex(commit), hex(reserve)).1, hex(size), "{line}");
        seen += 1;
    }
    assert_eq!(seen, 13);
    let (ctx, low) = crate::win32::nt6::testing::x64();
    let mut m = crate::win32::nt6::testing::Calls::new(low);
    ctx.shared.borrow_mut().stack = Header { reserve: 0x80_0000, commit: 0x1000 };
    let fiber = super::super::call(&ctx, &mut m, "CreateFiber", &[0, MAIN, 5]).unwrap().wide.unwrap();
    let [base, limit, bottom] = [16, 24, 32].map(|at| m.read_u64_at(fiber + at).unwrap());
    assert_eq!((base - bottom, base - limit), (0x80_0000, 0x1000));
}

#[test]
fn a_new_fibers_stack_is_committed_and_reserved_as_on_windows() {
    // (commit, reserve) asked, the probe's case: base-limit and
    // base-dealloc as Windows answered.
    for (commit, reserve, case) in [(0, 0, "stack-default"), (0x10000, 0, "stack-10000"), (0x3000, 0x40000, "stack-ex-3000-40000"), (0x50000, 0x20000, "stack-ex-50000-20000"), (0x1234, 0x12345, "stack-ex-1234-12345")] {
        let line = windows(case);
        let (committed, reserved) = stack_sizes(Header::default(), commit, reserve);
        assert_eq!(format!("{reserved:#x}"), field(&line, "base-dealloc"), "{case}");
        assert_eq!(format!("{committed:#x}"), field(&line, "base-limit"), "{case}");
    }
}
