//! Differential tests of 64-bit mode (#1322): the forms of part 1 and
//! the 64-bit ones, with random REX prefixes (W, R, X, B; sometimes two),
//! random prefix orders, 64-bit register values (garbage in the upper
//! halves, non-canonical ones), RIP-relative operands, instructions
//! across a page end; run on the interpreter and on Unicorn in 64-bit
//! mode, comparing the sixteen registers, RIP, RFLAGS, memory and the
//! exit.
//!
//! On top of what `diff` does not compare (see there):
//! - a non-canonical access: the CPU's `#GP`/`#SS` against Unicorn's
//!   unmapped access (Unicorn runs 64-bit code without paging, where
//!   QEMU checks nothing), and `#SS` against QEMU's `#GP`;
//! - a REX before another prefix: CPUs ignore it, QEMU 5 (Unicorn's) does
//!   not; never generated, the `pure64` tests pin it;
//! - 66 on near branches: Intel's CPUs ignore it, QEMU 5 cuts RIP to 16
//!   bits (AMD's way); never generated, pinned in `pure64`;
//! - `syscall`, `sysret`, `swapgs`: Unicorn runs at CPL 0 (`pure64`);
//! - where QEMU 5 differs from the manuals (never generated, `pure64`
//!   pins them): `lahf`/`sahf` with a REX prefix (QEMU uses SPL for AH),
//!   C6/C7 with REX.R (QEMU: `#UD`; CPUs ignore REX.R in a `/digit`),
//!   `popcnt` with 66 and REX.W (QEMU: 16 bits), `shld`/`shrd` with an
//!   imm8 and a RIP-relative operand (QEMU leaves the imm8 out of RIP);
//! - fault addresses: QEMU cuts them to 52 bits; a non-canonical access
//!   QEMU may even find mapped (its low 52 bits): ours `#GP`/`#SS`
//!   passes against any QEMU fault or completion, with registers,
//!   memory and RIP not compared (`pure64` checks those faults).

use std::cell::RefCell;
use std::format;
use std::rc::Rc;
use std::string::String;
use std::vec::Vec;

use unicorn_engine::{Arch, HookType, MemType, Mode, Prot, RegisterX86 as Ux, Unicorn};

use super::forms::{Form, Imm, M, BRANCH, DIV, DSHIFT, FLOOD, LOCK, NO66, NO67, POPF, STRING};
use super::{random_value, Rng, CODE, CODE_AT, FS_BASE, GS_BASE, REGIONS, STACK};
use crate::tests::TestMemory;
use crate::tests::{R, W, X};
use crate::{flags::*, Access, Cpu, Exit, Seg};

/// Form kinds of 64-bit mode only (above `forms`' bits).
/// REX.W always (cmpxchg16b).
pub(crate) const REXW: u32 = 0x1000;
/// The memory operand 16-byte aligned most of the time.
pub(crate) const ALIGN16: u32 = 0x2000;

const COMPARED: u32 = ARITH | DF | TF | NT | AC | ID;
const QEMU_ADDRESS: u64 = (1 << 52) - 1;

#[derive(Clone)]
pub(crate) struct State {
    pub regs: [u64; 16],
    pub eflags: u32,
    pub memory: Vec<Vec<u8>>,
    pub code: Vec<u8>,
    pub code_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Done,
    Fault(u64, Access),
    Vector(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct After {
    pub outcome: Outcome,
    pub regs: [u64; 16],
    pub rip: u64,
    pub eflags: u32,
    pub memory: Vec<Vec<u8>>,
}

/// A 64-bit register value: mostly part 1's (addresses in the regions,
/// small numbers, edges), else garbage above, sign-extended values,
/// random and non-canonical ones.
pub(crate) fn value64(rng: &mut Rng) -> u64 {
    const EDGES: [u64; 10] = [0, 1, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 0x1_0000_0000, 0x7FFF_FFFF_FFFF_FFFF, 0x8000_0000_0000_0000, u64::MAX, 0x0000_8000_0000_0000];
    match rng.below(14) {
        0..=7 => random_value(rng) as u64,
        8 => random_value(rng) as u64 | rng.next() << 32,
        9 => rng.below(0x100),
        10 => rng.next(),
        11 => rng.next() as i32 as i64 as u64,
        _ => rng.pick(&EDGES),
    }
}

pub(crate) fn random_state(rng: &mut Rng) -> State {
    let mut regs = [0u64; 16];
    for r in regs.iter_mut() {
        *r = value64(rng);
    }
    regs[4] = match rng.below(20) {
        0 | 1 => STACK.0 + rng.below(0x10),
        2 | 3 => STACK.1 - rng.below(0x10),
        _ => STACK.0 + 0x1000 + rng.below(0x100) * 8,
    };
    let mut eflags = RESERVED1 | IF | (rng.next() as u32 & ARITH);
    if rng.chance(20) {
        eflags |= DF;
    }
    let memory = REGIONS.iter().map(|&(_, len, _)| (0..len / 8).flat_map(|_| rng.next().to_le_bytes()).collect()).collect();
    State { regs, eflags, memory, code: Vec::new(), code_at: CODE_AT }
}

/// One case of `form` in 64-bit mode: its bytes in `state.code`, placed
/// at `at` (or where it falls at random).
pub(crate) fn generate(form: &Form, rng: &mut Rng, state: &mut State, at: Option<u64>) {
    let has_modrm = form.modrm != M::None;
    let branch = form.kind & BRANCH != 0;
    let string = form.kind & STRING != 0;
    let mut prefixes = Vec::new();
    let o16 = form.kind & NO66 == 0 && !branch && rng.chance(15);
    if o16 {
        prefixes.push(0x66);
    }
    let addressing = has_modrm || string || form.imm == Imm::Moffs || form.op == [0xD7] || form.op[0] & 0xFC == 0xE0;
    let a32 = addressing && form.kind & NO67 == 0 && rng.chance(12);
    if a32 {
        prefixes.push(0x67);
    }
    if (has_modrm || string || form.imm == Imm::Moffs) && rng.chance(15) {
        prefixes.push(rng.pick(&[0x26, 0x2E, 0x36, 0x3E, 0x64, 0x65]));
    }
    let lock = form.kind & LOCK != 0 && rng.chance(30);
    if lock {
        prefixes.push(0xF0);
    }
    if string && rng.chance(60) {
        prefixes.push(rng.pick(&[0xF2, 0xF3]));
        let count = rng.below(24);
        // With 67 only ECX counts: garbage above.
        state.regs[1] = if a32 { (rng.next() << 32) | count } else { count };
    }
    if form.kind & FLOOD != 0 {
        for _ in 0..rng.below(17) {
            prefixes.push(rng.pick(&[0x26, 0x3E, 0x66]));
        }
    }
    for i in (1..prefixes.len()).rev() {
        prefixes.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let mut code = prefixes;
    // A form's own mandatory prefixes (F3 90, F3 0F B8) come before REX.
    let lead = form.op.iter().take_while(|b| matches!(b, 0x66 | 0xF2 | 0xF3)).count();
    code.extend_from_slice(&form.op[..lead]);
    // (QEMU 5's lahf and sahf with a REX prefix use SPL for AH.)
    let no_rex = matches!(form.op[..], [0x9E] | [0x9F]);
    let rex = if no_rex {
        0
    } else if form.kind & REXW != 0 {
        0x48 | rng.below(8) as u8
    } else if rng.chance(65) {
        0x40 | rng.below(16) as u8
    } else {
        0
    };
    // (QEMU 5: C6/C7 with REX.R are #UD there, CPUs ignore REX.R in a
    // /digit; popcnt with 66 and REX.W is 16-bit there, 64 on CPUs.)
    let rex = match form.op[..] {
        [0xC6] | [0xC7] => rex & !4,
        [0xF3, 0x0F, 0xB8] if o16 => rex & !8,
        _ => rex,
    };
    if rex != 0 {
        if rng.chance(5) {
            // Two REX: the last counts.
            code.push(0x40 | rng.below(16) as u8);
        }
        code.push(rex);
    }
    let w = rex & 8 != 0;
    code.extend_from_slice(&form.op[lead..]);
    if form.spread > 1 {
        *code.last_mut().unwrap() += rng.below(form.spread as u64) as u8;
    }
    let mut rip_disp = None;
    if has_modrm {
        let memory_only = lock || matches!(form.modrm, M::Mem | M::MemFixed(_));
        let mut mode = if memory_only { rng.below(3) as u8 } else { rng.pick(&[0u8, 0, 1, 1, 2, 3, 3, 3]) };
        let reg = match form.modrm {
            M::Fixed(r) | M::MemFixed(r) => r,
            _ => rng.below(8) as u8,
        };
        let mut rm = rng.below(8) as u8;
        // (QEMU 5 forgets shld/shrd's imm8 after a RIP-relative operand.)
        let rip_ok = !(form.kind & DSHIFT != 0 && form.imm == Imm::B);
        if !rip_ok && mode == 0 && rm == 5 {
            rm = 6;
        }
        if mode != 3 && rip_ok && rng.chance(15) {
            // RIP-relative.
            mode = 0;
            rm = 5;
        }
        if form.kind & ALIGN16 != 0 && rng.chance(80) {
            mode = 0;
            rm = rng.pick(&[0u8, 1, 2, 3, 6, 7]);
            let r = (rm | (rex & 1) << 3) as usize;
            state.regs[r] = (random_value(rng) as u64) & !15;
        }
        code.push(mode << 6 | reg << 3 | rm);
        if mode == 0 && rm == 5 {
            rip_disp = Some(code.len());
            code.extend_from_slice(&[0; 4]);
        } else if mode != 3 {
            address_bytes(rng, &mut code, mode, rm);
        }
    }
    let small = form.kind & DSHIFT != 0 && o16 && !w;
    let movabs = w && form.op.len() == 1 && form.op[0] & 0xF8 == 0xB8;
    match form.imm {
        Imm::None => {}
        Imm::B if small => code.push(rng.below(17) as u8),
        Imm::B => code.push(rng.next() as u8),
        Imm::W => code.extend_from_slice(&(rng.next() as u16 & 0x7FFF).to_le_bytes()),
        Imm::Z if movabs => code.extend_from_slice(&value64(rng).to_le_bytes()),
        Imm::Z if o16 && !w => code.extend_from_slice(&(rng.next() as u16).to_le_bytes()),
        Imm::Z => code.extend_from_slice(&(rng.next() as u32).to_le_bytes()),
        Imm::Enter => {
            code.extend_from_slice(&(rng.below(0x40) as u16).to_le_bytes());
            code.push(rng.pick(&[0u8, 0, 1, 2, 3, 5, 33]));
        }
        Imm::Moffs => {
            let at = if rng.chance(80) { random_value(rng) as u64 } else { value64(rng) };
            if a32 {
                code.extend_from_slice(&(at as u32).to_le_bytes());
            } else {
                code.extend_from_slice(&at.to_le_bytes());
            }
        }
    }
    if small {
        state.regs[1] = (state.regs[1] & !0xFF) | rng.below(17);
    }
    if form.kind & DIV != 0 && rng.chance(50) {
        state.regs[2] = if rng.chance(50) { rng.below(4) } else { rng.below(4).wrapping_neg() };
    }
    if form.kind & POPF != 0 {
        let sp = state.regs[4];
        let (start, len, _) = REGIONS[3];
        if sp >= start && sp + 1 < start + len {
            state.memory[3][(sp + 1 - start) as usize] &= !1;
        }
    }
    state.code_at = match at {
        Some(at) => at,
        None if rng.chance(8) => CODE + 0x1000 - 1 - rng.below(code.len() as u64),
        None => CODE_AT,
    };
    if let Some(at) = rip_disp {
        let end = state.code_at + code.len() as u64;
        let target = if rng.chance(90) {
            let (start, len, _) = rng.pick(REGIONS);
            start + rng.below(len + 0x20) - 0x10
        } else {
            random_value(rng) as u64 & 0x7FFF_FFFF
        };
        let target = if form.kind & ALIGN16 != 0 { target & !15 } else { target };
        code[at..at + 4].copy_from_slice(&(target.wrapping_sub(end) as u32).to_le_bytes());
    }
    state.code = code;
}

/// SIB and displacement (not RIP-relative): mostly small or into the
/// regions; a SIB without base takes an absolute disp32.
fn address_bytes(rng: &mut Rng, code: &mut Vec<u8>, mode: u8, rm: u8) {
    let mut base = rm;
    if rm == 4 {
        let mut sib = rng.next() as u8;
        if rng.chance(40) {
            sib = (sib & 0xC7) | 4 << 3;
        }
        base = sib & 7;
        code.push(sib);
    }
    match mode {
        0 if base == 5 => code.extend_from_slice(&random_value(rng).to_le_bytes()),
        1 => code.push(rng.next() as u8),
        2 => {
            let disp = if rng.chance(70) { (rng.below(0x200) as i32 - 0x100) as u32 } else { random_value(rng) };
            code.extend_from_slice(&disp.to_le_bytes());
        }
        _ => {}
    }
}

fn run_ours(state: &State, until_end: bool, selectors: [u16; 6]) -> After {
    run_ours_with(state, until_end, selectors, |_| {}).0
}

/// `run_ours` with `setup` on the CPU before it starts (the x87/SSE
/// state); the CPU after.
pub(crate) fn run_ours_with(state: &State, until_end: bool, selectors: [u16; 6], setup: impl FnOnce(&mut Cpu)) -> (After, Cpu) {
    let mut mem = TestMemory::default();
    mem.map(CODE, 0x1000, R | W | X);
    for (i, &(start, len, perms)) in REGIONS.iter().enumerate() {
        mem.map(start, len, perms);
        mem.poke(start, &state.memory[i]);
    }
    let fits = state.code.len().min((CODE + 0x1000 - state.code_at) as usize);
    mem.poke(state.code_at, &state.code[..fits]);
    let mut cpu = Cpu::new();
    cpu.mode = crate::Mode::Long64;
    cpu.gpr = state.regs;
    cpu.eflags = state.eflags;
    cpu.rip = state.code_at;
    cpu.selector = selectors;
    cpu.base[Seg::Fs as usize] = FS_BASE;
    cpu.base[Seg::Gs as usize] = GS_BASE;
    setup(&mut cpu);
    let end = state.code_at + state.code.len() as u64;
    let mut outcome = Outcome::Done;
    for n in 0..100_000 {
        if n > 0 && (!until_end || cpu.rip == end) {
            break;
        }
        if let Err(exit) = cpu.step(&mut mem) {
            outcome = match exit {
                Exit::PageFault(f) => Outcome::Fault(f.address, f.access),
                Exit::Debug => Outcome::Vector(1),
                Exit::Breakpoint => Outcome::Vector(3),
                Exit::Interrupt(n) => Outcome::Vector(n),
                Exit::DivideError => Outcome::Vector(0),
                Exit::InvalidOpcode => Outcome::Vector(6),
                Exit::StackFault => Outcome::Vector(12),
                Exit::GeneralProtection => Outcome::Vector(13),
                Exit::FloatingPoint => Outcome::Vector(16),
                Exit::SimdFloatingPoint => Outcome::Vector(19),
                other => panic!("{other:?} from {:02X?}", state.code),
            };
            break;
        }
    }
    let after = After {
        outcome,
        regs: cpu.gpr,
        rip: cpu.rip,
        eflags: cpu.eflags,
        memory: REGIONS.iter().map(|&(start, len, _)| mem.peek(start, len as usize)).collect(),
    };
    (after, cpu)
}

const GPRS: [Ux; 16] = [
    Ux::RAX,
    Ux::RCX,
    Ux::RDX,
    Ux::RBX,
    Ux::RSP,
    Ux::RBP,
    Ux::RSI,
    Ux::RDI,
    Ux::R8,
    Ux::R9,
    Ux::R10,
    Ux::R11,
    Ux::R12,
    Ux::R13,
    Ux::R14,
    Ux::R15,
];

/// Unicorn in 64-bit mode, set up once per test.
pub(crate) struct Oracle {
    pub uc: Unicorn<'static, ()>,
    seen: Rc<RefCell<Option<(Outcome, u64)>>>,
    pub selectors: [u16; 6],
}

impl Oracle {
    pub fn new() -> Self {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        uc.ctl_set_cpu_model(15).unwrap();
        uc.mem_map(CODE, 0x1000, Prot::ALL).unwrap();
        for &(start, len, perms) in REGIONS {
            let prot = if perms & W != 0 { Prot::READ | Prot::WRITE } else { Prot::READ };
            uc.mem_map(start, len, prot).unwrap();
        }
        uc.reg_write(Ux::FS_BASE, FS_BASE).unwrap();
        uc.reg_write(Ux::GS_BASE, GS_BASE).unwrap();
        let mut selectors = [0u16; 6];
        for (i, r) in [Ux::ES, Ux::CS, Ux::SS, Ux::DS, Ux::FS, Ux::GS].iter().enumerate() {
            selectors[i] = uc.reg_read(*r).unwrap() as u16;
        }
        let seen: Rc<RefCell<Option<(Outcome, u64)>>> = Rc::new(RefCell::new(None));
        let s = seen.clone();
        uc.add_mem_hook(
            HookType::MEM_READ_UNMAPPED
                | HookType::MEM_WRITE_UNMAPPED
                | HookType::MEM_FETCH_UNMAPPED
                | HookType::MEM_READ_PROT
                | HookType::MEM_WRITE_PROT
                | HookType::MEM_FETCH_PROT,
            0,
            u64::MAX,
            move |_, kind, address, _, _| {
                let access = match kind {
                    MemType::WRITE_UNMAPPED | MemType::WRITE_PROT => Access::Write,
                    MemType::FETCH_UNMAPPED | MemType::FETCH_PROT => Access::Execute,
                    _ => Access::Read,
                };
                s.borrow_mut().get_or_insert((Outcome::Fault(address, access), 0));
                false
            },
        )
        .unwrap();
        let s = seen.clone();
        uc.add_intr_hook(move |uc, n| {
            let rip = uc.reg_read(Ux::RIP).unwrap();
            s.borrow_mut().get_or_insert((Outcome::Vector(n as u8), rip));
            uc.emu_stop().unwrap();
        })
        .unwrap();
        let s = seen.clone();
        uc.add_insn_invalid_hook(move |uc| {
            let rip = uc.reg_read(Ux::RIP).unwrap();
            s.borrow_mut().get_or_insert((Outcome::Vector(6), rip));
            false
        })
        .unwrap();
        Oracle { uc, seen, selectors }
    }

    pub fn run(&mut self, state: &State, until_end: bool) -> After {
        let uc = &mut self.uc;
        let mut code_page = std::vec![0u8; 0x1000];
        let off = (state.code_at - CODE) as usize;
        let n = state.code.len().min(0x1000 - off);
        code_page[off..off + n].copy_from_slice(&state.code[..n]);
        uc.mem_write(CODE, &code_page).unwrap();
        uc.ctl_remove_cache(CODE, CODE + 0x1000).unwrap();
        for (i, &(start, _, _)) in REGIONS.iter().enumerate() {
            uc.mem_write(start, &state.memory[i]).unwrap();
        }
        for (i, r) in GPRS.iter().enumerate() {
            uc.reg_write(*r, state.regs[i]).unwrap();
        }
        uc.reg_write(Ux::RFLAGS, state.eflags as u64).unwrap();
        *self.seen.borrow_mut() = None;
        let end = state.code_at + state.code.len() as u64;
        let count = if until_end { 0 } else { 1 };
        let result = uc.emu_start(state.code_at, end, 1_000_000, count);
        let seen = *self.seen.borrow();
        let mut rip = uc.reg_read(Ux::RIP).unwrap();
        let outcome = match seen {
            Some((o @ Outcome::Vector(_), at)) => {
                rip = at;
                o
            }
            Some((o, _)) => o,
            None => {
                result.unwrap_or_else(|e| panic!("unicorn: {e:?} at {rip:#x} for {:02X?}", state.code));
                Outcome::Done
            }
        };
        let mut regs = [0u64; 16];
        for (i, r) in GPRS.iter().enumerate() {
            regs[i] = uc.reg_read(*r).unwrap();
        }
        After {
            outcome,
            regs,
            rip,
            eflags: uc.reg_read(Ux::RFLAGS).unwrap() as u32,
            memory: REGIONS.iter().map(|&(start, len, _)| uc.mem_read_as_vec(start, len as usize).unwrap()).collect(),
        }
    }
}

pub(crate) fn compare(state: &State, ours: &After, theirs: &After, undef: u32, rmw: bool, any_read: bool) -> Option<String> {
    let mut why = Vec::new();
    let end = state.code_at + state.code.len() as u64;
    let mut rip_too = true;
    let agree = match (ours.outcome, theirs.outcome) {
        (Outcome::Fault(a, k), Outcome::Fault(b, l)) => {
            // QEMU reports addresses cut to 52 bits (its physical
            // address width: Unicorn runs without paging).
            let a = a & QEMU_ADDRESS;
            let same_page_after_crossing = a & 0xFFF == 0 && a & !0xFFF == b & !0xFFF;
            let address = a == b || same_page_after_crossing || (any_read && k == Access::Read);
            let kind = k == l || (rmw && k == Access::Write && l == Access::Read);
            address && kind
        }
        // A non-canonical access: QEMU without paging sees an unmapped
        // address, cut to 52 bits (so no longer recognisable). And an
        // instruction longer than 15 bytes running into an unmapped
        // page: the CPU's #GP needs no 16th byte, QEMU fetches it.
        (Outcome::Vector(12 | 13), Outcome::Fault(..)) => true,
        // #GP where the CPU gives #SS.
        (Outcome::Vector(12), Outcome::Vector(13)) => true,
        // A non-canonical address whose low 52 bits QEMU finds mapped.
        (Outcome::Vector(12 | 13), Outcome::Done) => true,
        (Outcome::Fault(a, Access::Execute), Outcome::Vector(6)) => a >= state.code_at && a < end,
        (Outcome::Done, Outcome::Fault(b, Access::Execute)) if b == ours.rip & QEMU_ADDRESS || (b == CODE + 0x1000 && (end >= b || (CODE..b).contains(&ours.rip))) => {
            rip_too = b == ours.rip;
            true
        }
        (a, b) => a == b,
    };
    if !agree {
        why.push(format!("exit: ours {:?}, unicorn {:?}", ours.outcome, theirs.outcome));
    }
    let faulted = matches!(ours.outcome, Outcome::Fault(..) | Outcome::Vector(0 | 5 | 6 | 12 | 13));
    if !faulted && ours.regs != theirs.regs {
        let names = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];
        for i in 0..16 {
            if ours.regs[i] != theirs.regs[i] {
                why.push(format!("{}: ours {:#x}, unicorn {:#x}", names[i], ours.regs[i], theirs.regs[i]));
            }
        }
    }
    let qemu_past = faulted && theirs.rip == end;
    // A non-canonical access QEMU let through faults at the next one.
    let qemu_on = matches!((ours.outcome, theirs.outcome), (Outcome::Vector(12 | 13), Outcome::Fault(..) | Outcome::Done));
    if rip_too && !qemu_past && !qemu_on && ours.rip != theirs.rip {
        why.push(format!("rip: ours {:#x}, unicorn {:#x}", ours.rip, theirs.rip));
    }
    let mask = COMPARED & !undef;
    if matches!(ours.outcome, Outcome::Done | Outcome::Vector(3 | 4 | 1)) && ours.eflags & mask != theirs.eflags & mask {
        why.push(format!("rflags: ours {:#x}, unicorn {:#x} (differ {:#x})", ours.eflags & mask, theirs.eflags & mask, (ours.eflags ^ theirs.eflags) & mask));
    }
    // QEMU may have written before it reached the non-canonical access.
    if !qemu_on {
        for (i, (a, b)) in ours.memory.iter().zip(&theirs.memory).enumerate() {
            if let Some(at) = a.iter().zip(b).position(|(x, y)| x != y) {
                why.push(format!("memory at {:#x}: ours {:02X?}, unicorn {:02X?}", REGIONS[i].0 + at as u64, &a[at..(at + 8).min(a.len())], &b[at..(at + 8).min(b.len())]));
            }
        }
    }
    if why.is_empty() {
        return None;
    }
    Some(format!("{:02X?} at {:#x}, regs {:X?}, rflags {:#x}:\n    {}", state.code, state.code_at, state.regs, state.eflags, why.join("\n    ")))
}

/// As `diff::check_forms`, in 64-bit mode. The count of cases that ran
/// to the end.
pub(crate) fn check_forms(forms: &[Form], cases: usize, seed: u64) -> usize {
    let mut oracle = Oracle::new();
    let mut rng = Rng::new(seed);
    let mut failures = Vec::new();
    let mut done = 0;
    for form in forms {
        let mut failed = 0;
        for _ in 0..cases {
            let mut state = random_state(&mut rng);
            generate(form, &mut rng, &mut state, None);
            let ours = run_ours(&state, form.until_end(), oracle.selectors);
            let theirs = oracle.run(&state, form.until_end());
            if ours.outcome == Outcome::Done {
                done += 1;
            }
            if let Some(why) = compare(&state, &ours, &theirs, form.undef, form.rmw(), form.any_read()) {
                failed += 1;
                if failed <= 3 && failures.len() < 40 {
                    failures.push(format!("{}: {why}", form.name));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
    done
}

/// Random straight-line sequences of `len` forms, in 64-bit mode.
pub(crate) fn check_sequences(forms: &[Form], sequences: usize, len: usize, seed: u64) {
    let mut oracle = Oracle::new();
    let mut rng = Rng::new(seed);
    let mut failures = Vec::new();
    let straight: Vec<&Form> = forms.iter().filter(|f| f.straight()).collect();
    for _ in 0..sequences {
        let mut state = random_state(&mut rng);
        let mut code = Vec::new();
        let mut undef = 0;
        let mut names = Vec::new();
        for _ in 0..len {
            let form = straight[rng.below(straight.len() as u64) as usize];
            let mut one = state.clone();
            // A RIP-relative operand counts from where it lands.
            generate(form, &mut rng, &mut one, Some(CODE_AT + code.len() as u64));
            state.regs = one.regs;
            state.memory = one.memory;
            code.extend_from_slice(&one.code);
            undef |= form.undef;
            names.push(form.name.clone());
        }
        state.code = code;
        let ours = run_ours(&state, true, oracle.selectors);
        let theirs = oracle.run(&state, true);
        if let Some(why) = compare(&state, &ours, &theirs, undef, true, false) {
            if failures.len() < 20 {
                failures.push(format!("{names:?}: {why}"));
            }
        }
    }
    assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
}
