//! Differential tests: each instruction form, from many pseudo-random
//! states (fixed seeds), on the interpreter and on Unicorn (QEMU's TCG,
//! a Nehalem); registers, EFLAGS, memory and the exit must agree.
//!
//! What is not compared:
//! - flags the manuals leave undefined, per form (`Form::undef`);
//! - the fault address of an access that crosses into a page it may not
//!   touch, past its page: QEMU reports an address in that page that is
//!   not always its first byte (the interpreter: the first byte);
//! - the access kind of a read-modify-write destination's fault on an
//!   unmapped page: the interpreter says write (as the CPU's error code
//!   does), QEMU read;
//! - IF and IOPL after `popf`: Unicorn runs at CPL 0;
//! - the registers after a fault (QEMU leaves some an instruction wrote
//!   before it faulted: `popa`, `cmpxchg8b`); EIP is compared;
//! - which operand of `cmps` faults first when both would;
//! - a fetch fault in an instruction's bytes against QEMU's `#UD` for it
//!   (the CPU's priorities put the fetch fault first), and a fetch fault
//!   QEMU takes at the next instruction after a branch.
//!
//! Not run here, because QEMU differs from the CPUs (pinned by the `pure`
//! tests instead): `int1` (`F1`, QEMU: `#UD`), `test` as `F6/F7 /1`
//! (QEMU: `#UD`), `lock neg` (QEMU's flags are wrong), `ret imm16` of
//! 0x8000 and up (QEMU sign-extends the count), `cmpxchg8b` in sequences
//! (QEMU loses SF from a pending `or` before it).

use std::cell::RefCell;
use std::format;
use std::rc::Rc;
use std::string::String;
use std::vec::Vec;

use unicorn_engine::{Arch, HookType, MemType, Mode, Prot, RegisterX86 as Ux, Unicorn};

use super::{TestMemory, R, W, X};
use crate::{flags::*, Access, Cpu, Exit, Seg};

mod ext;
mod forms;
mod forms_more;
mod long64;
mod long64_forms;

pub(crate) use forms::Form;

/// The layout both sides share.
pub(crate) const CODE: u64 = 0x1000;
const CODE_AT: u64 = CODE + 0x100;
const FS_BASE: u64 = 0x30000;
const GS_BASE: u64 = 0x31000;
/// Far from anything FS or GS plus a register value reaches.
const GDT: u64 = 0x7FF0_0000;
/// Regions compared after each case: (start, length, permissions).
const REGIONS: &[(u64, u64, u8)] = &[
    (0x8000, 0x2000, R | W),
    (0x10000, 0x4000, R | W),
    (0x14000, 0x1000, R),
    (0x20000, 0x2000, R | W),
    (FS_BASE, 0x1000, R | W),
    (GS_BASE, 0x1000, R | W),
];
const STACK: (u64, u64) = (0x20000, 0x22000);
/// Selectors as the GDT below has them.
const SELECTORS: [u16; 6] = [0x10, 0x08, 0x10, 0x10, 0x18, 0x20];
/// The flags compared (but a form's undefined ones).
const COMPARED: u32 = ARITH | DF | TF | NT | AC | ID;

pub(crate) struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }
}

/// A test's starting point.
#[derive(Clone)]
pub(crate) struct State {
    pub regs: [u32; 8],
    pub eflags: u32,
    pub memory: Vec<Vec<u8>>,
    pub code: Vec<u8>,
    pub code_at: u64,
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Done,
    Fault(u64, Access),
    /// An interrupt or exception vector.
    Vector(u8),
}

/// What a run left.
#[derive(Clone, Debug, PartialEq, Eq)]
struct After {
    outcome: Outcome,
    regs: [u32; 8],
    eip: u32,
    eflags: u32,
    memory: Vec<Vec<u8>>,
}

/// A register value a test may start with: mostly addresses in the
/// regions (so memory operands land there, or just past them), small
/// numbers and edge values.
pub(crate) fn random_value(rng: &mut Rng) -> u32 {
    const EDGES: [u32; 12] = [0, 1, 2, 0x7F, 0x80, 0xFF, 0x7FFF, 0x8000, 0xFFFF, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF];
    match rng.below(10) {
        0..=4 => {
            let (start, len, _) = rng.pick(REGIONS);
            (start + rng.below(len + 0x20)) as u32 - 0x10
        }
        5 | 6 => rng.below(0x100) as u32,
        7 | 8 => rng.next() as u32,
        _ => rng.pick(&EDGES),
    }
}

pub(crate) fn random_state(rng: &mut Rng) -> State {
    let mut regs = [0u32; 8];
    for r in regs.iter_mut() {
        *r = random_value(rng);
    }
    regs[4] = match rng.below(10) {
        // Near the bottom (pushes fault) or the top (pops fault).
        0 => (STACK.0 + rng.below(0x10)) as u32,
        1 => (STACK.1 - rng.below(0x10)) as u32,
        _ => (STACK.0 + 0x1000 + rng.below(0x100) * 4) as u32,
    };
    let mut eflags = RESERVED1 | IF | (rng.next() as u32 & ARITH);
    if rng.chance(20) {
        eflags |= DF;
    }
    let memory = REGIONS.iter().map(|&(_, len, _)| (0..len / 8).flat_map(|_| rng.next().to_le_bytes()).collect()).collect();
    State { regs, eflags, memory, code: Vec::new(), code_at: CODE_AT }
}

/// The interpreter's side.
fn run_ours(state: &State, until_end: bool) -> After {
    let mut mem = TestMemory::default();
    mem.map(CODE, 0x1000, R | W | X);
    for (i, &(start, len, perms)) in REGIONS.iter().enumerate() {
        mem.map(start, len, perms);
        mem.poke(start, &state.memory[i]);
    }
    // What fits in the code page (the rest would be in the unmapped one).
    let fits = state.code.len().min((CODE + 0x1000 - state.code_at) as usize);
    mem.poke(state.code_at, &state.code[..fits]);
    let mut cpu = Cpu::new();
    for (i, v) in state.regs.iter().enumerate() {
        cpu.gpr[i] = *v as u64;
    }
    cpu.eflags = state.eflags;
    cpu.rip = state.code_at;
    cpu.selector = SELECTORS;
    cpu.base[Seg::Fs as usize] = FS_BASE;
    cpu.base[Seg::Gs as usize] = GS_BASE;
    let end = state.code_at + state.code.len() as u64;
    let mut outcome = Outcome::Done;
    for n in 0..100_000 {
        if n > 0 && (!until_end || cpu.rip == end) {
            break;
        }
        match cpu.step(&mut mem) {
            Ok(()) => {}
            Err(exit) => {
                outcome = match exit {
                    Exit::PageFault(f) => Outcome::Fault(f.address, f.access),
                    Exit::Debug => Outcome::Vector(1),
                    Exit::Breakpoint => Outcome::Vector(3),
                    Exit::Interrupt(n) => Outcome::Vector(n),
                    Exit::DivideError => Outcome::Vector(0),
                    Exit::InvalidOpcode => Outcome::Vector(6),
                    Exit::BoundRange => Outcome::Vector(5),
                    Exit::GeneralProtection => Outcome::Vector(13),
                    other => panic!("{other:?} from {:02X?}", state.code),
                };
                break;
            }
        }
    }
    let mut regs = [0u32; 8];
    for (i, r) in regs.iter_mut().enumerate() {
        *r = cpu.gpr[i] as u32;
    }
    After {
        outcome,
        regs,
        eip: cpu.rip as u32,
        eflags: cpu.eflags,
        memory: REGIONS.iter().map(|&(start, len, _)| mem.peek(start, len as usize)).collect(),
    }
}

const GPRS: [Ux; 8] = [Ux::EAX, Ux::ECX, Ux::EDX, Ux::EBX, Ux::ESP, Ux::EBP, Ux::ESI, Ux::EDI];

/// Unicorn, set up once per test: the regions, a GDT with FS and GS at
/// their bases, hooks that stop at the first fault or interrupt.
pub(crate) struct Oracle {
    uc: Unicorn<'static, ()>,
    seen: Rc<RefCell<Option<(Outcome, u32)>>>,
}

fn descriptor(base: u64, access: u8) -> [u8; 8] {
    [0xFF, 0xFF, base as u8, (base >> 8) as u8, (base >> 16) as u8, access, 0xCF, (base >> 24) as u8]
}

impl Oracle {
    pub fn new() -> Self {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        // Nehalem: POPCNT, no BMI or LZCNT (rep bsf is bsf).
        uc.ctl_set_cpu_model(15).unwrap();
        uc.mem_map(CODE, 0x1000, Prot::ALL).unwrap();
        for &(start, len, perms) in REGIONS {
            let prot = if perms & W != 0 { Prot::READ | Prot::WRITE } else { Prot::READ };
            uc.mem_map(start, len, prot).unwrap();
        }
        uc.mem_map(GDT, 0x1000, Prot::READ | Prot::WRITE).unwrap();
        let mut gdt = [0u8; 40];
        gdt[8..16].copy_from_slice(&descriptor(0, 0x9A));
        gdt[16..24].copy_from_slice(&descriptor(0, 0x92));
        gdt[24..32].copy_from_slice(&descriptor(FS_BASE, 0x92));
        gdt[32..40].copy_from_slice(&descriptor(GS_BASE, 0x92));
        uc.mem_write(GDT, &gdt).unwrap();
        let mut gdtr = [0u8; 24];
        gdtr[8..16].copy_from_slice(&GDT.to_le_bytes());
        gdtr[16..20].copy_from_slice(&39u32.to_le_bytes());
        uc.reg_write_long(Ux::GDTR, &gdtr).unwrap();
        for (r, s) in [(Ux::ES, 0), (Ux::CS, 1), (Ux::SS, 2), (Ux::DS, 3), (Ux::FS, 4), (Ux::GS, 5)] {
            uc.reg_write(r, SELECTORS[s] as u64).unwrap();
        }
        let seen: Rc<RefCell<Option<(Outcome, u32)>>> = Rc::new(RefCell::new(None));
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
            let eip = uc.reg_read(Ux::EIP).unwrap() as u32;
            s.borrow_mut().get_or_insert((Outcome::Vector(n as u8), eip));
            uc.emu_stop().unwrap();
        })
        .unwrap();
        let s = seen.clone();
        uc.add_insn_invalid_hook(move |uc| {
            let eip = uc.reg_read(Ux::EIP).unwrap() as u32;
            s.borrow_mut().get_or_insert((Outcome::Vector(6), eip));
            false
        })
        .unwrap();
        Oracle { uc, seen }
    }

    fn run(&mut self, state: &State, until_end: bool) -> After {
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
            uc.reg_write(*r, state.regs[i] as u64).unwrap();
        }
        uc.reg_write(Ux::EFLAGS, state.eflags as u64).unwrap();
        *self.seen.borrow_mut() = None;
        let end = state.code_at + state.code.len() as u64;
        let count = if until_end { 0 } else { 1 };
        let result = uc.emu_start(state.code_at, end, 1_000_000, count);
        let seen = *self.seen.borrow();
        let mut eip = uc.reg_read(Ux::EIP).unwrap() as u32;
        let outcome = match seen {
            Some((o @ Outcome::Vector(_), at)) => {
                eip = at;
                o
            }
            Some((o, _)) => o,
            None => {
                result.unwrap_or_else(|e| panic!("unicorn: {e:?} at {eip:#x} for {:02X?}", state.code));
                Outcome::Done
            }
        };
        let mut regs = [0u32; 8];
        for (i, r) in GPRS.iter().enumerate() {
            regs[i] = uc.reg_read(*r).unwrap() as u32;
        }
        After {
            outcome,
            regs,
            eip,
            eflags: uc.reg_read(Ux::EFLAGS).unwrap() as u32,
            memory: REGIONS.iter().map(|&(start, len, _)| uc.mem_read_as_vec(start, len as usize).unwrap()).collect(),
        }
    }
}

/// One case: its name and the reasons it differs, if it does.
fn compare(state: &State, ours: &After, theirs: &After, undef: u32, rmw: bool, any_read: bool) -> Option<String> {
    let mut why = Vec::new();
    let end = state.code_at + state.code.len() as u64;
    let mut eip_too = true;
    let outcomes_agree = match (ours.outcome, theirs.outcome) {
        (Outcome::Fault(a, k), Outcome::Fault(b, l)) => {
            let same_page_after_crossing = a & 0xFFF == 0 && a & !0xFFF == b & !0xFFF;
            let address = a == b || same_page_after_crossing || (any_read && k == Access::Read);
            let kind = k == l || (rmw && k == Access::Write && l == Access::Read);
            address && kind
        }
        // An instruction whose bytes run into an unmapped page and that is
        // invalid: the fetch fault comes first on a CPU (its priority is
        // above #UD's); QEMU decodes as far as it can first.
        (Outcome::Fault(a, Access::Execute), Outcome::Vector(6)) => a >= state.code_at && a < end,
        // Unicorn fetches the next instruction (at the branch target, or
        // past the code page's end) before it stops: a fault there is
        // after this instruction.
        (Outcome::Done, Outcome::Fault(b, Access::Execute))
            if b == ours.eip as u64 || (b == CODE + 0x1000 && (end >= b || (CODE..b).contains(&(ours.eip as u64)))) =>
        {
            eip_too = b == ours.eip as u64;
            true
        }
        (a, b) => a == b,
    };
    if !outcomes_agree {
        why.push(format!("exit: ours {:?}, unicorn {:?}", ours.outcome, theirs.outcome));
    }
    // After a fault QEMU does not put back every register an instruction
    // wrote before it (popa, cmpxchg8b, ...); the interpreter does (the
    // `pure` tests check it): EIP only then.
    let faulted = matches!(ours.outcome, Outcome::Fault(..) | Outcome::Vector(0 | 5 | 6 | 13));
    if !faulted && ours.regs != theirs.regs {
        let names = ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"];
        for i in 0..8 {
            if ours.regs[i] != theirs.regs[i] {
                why.push(format!("{}: ours {:#x}, unicorn {:#x}", names[i], ours.regs[i], theirs.regs[i]));
            }
        }
    }
    // QEMU's cmpxchg8b whose store faults leaves EIP past it.
    let qemu_past = faulted && theirs.eip as u64 == end;
    if eip_too && !qemu_past && ours.eip != theirs.eip {
        why.push(format!("eip: ours {:#x}, unicorn {:#x}", ours.eip, theirs.eip));
    }
    let mask = COMPARED & !undef;
    if matches!(ours.outcome, Outcome::Done | Outcome::Vector(3 | 4 | 1)) && ours.eflags & mask != theirs.eflags & mask {
        why.push(format!("eflags: ours {:#x}, unicorn {:#x} (differ {:#x})", ours.eflags & mask, theirs.eflags & mask, (ours.eflags ^ theirs.eflags) & mask));
    }
    for (i, (a, b)) in ours.memory.iter().zip(&theirs.memory).enumerate() {
        if let Some(at) = a.iter().zip(b).position(|(x, y)| x != y) {
            why.push(format!("memory at {:#x}: ours {:02X?}, unicorn {:02X?}", REGIONS[i].0 + at as u64, &a[at..(at + 8).min(a.len())], &b[at..(at + 8).min(b.len())]));
        }
    }
    if why.is_empty() {
        return None;
    }
    Some(format!("{:02X?} at {:#x}, regs {:08X?}, eflags {:#x}:\n    {}", state.code, state.code_at, state.regs, state.eflags, why.join("\n    ")))
}

/// Runs `cases` cases of each form, seeds from `seed`; panics listing
/// the first differences. The count of cases that ran to the end.
pub(crate) fn check_forms(forms: &[Form], cases: usize, seed: u64) -> usize {
    let mut oracle = Oracle::new();
    let mut rng = Rng::new(seed);
    let mut failures = Vec::new();
    let mut done = 0;
    for form in forms {
        let mut failed = 0;
        for _ in 0..cases {
            let mut state = random_state(&mut rng);
            form.generate(&mut rng, &mut state);
            let ours = run_ours(&state, form.until_end());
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

/// Random sequences of `len` forms from `forms` (none that branches),
/// run to their end.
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
            form.generate(&mut rng, &mut one);
            state.regs = one.regs;
            state.memory = one.memory;
            code.extend_from_slice(&one.code);
            // A flag undefined anywhere may flow on: not compared.
            undef |= form.undef;
            names.push(form.name.clone());
        }
        state.code = code;
        let ours = run_ours(&state, true);
        let theirs = oracle.run(&state, true);
        if let Some(why) = compare(&state, &ours, &theirs, undef, true, false) {
            if failures.len() < 20 {
                failures.push(format!("{names:?}: {why}"));
            }
        }
    }
    assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
}
