//! The CPU's state: registers, EFLAGS, segments, the mode; what stops it.

use crate::ext::Extended;
use crate::memory::Fault;

/// EFLAGS bits.
pub mod flags {
    pub const CF: u32 = 1 << 0;
    /// Bit 1 reads as 1 always.
    pub const RESERVED1: u32 = 1 << 1;
    pub const PF: u32 = 1 << 2;
    pub const AF: u32 = 1 << 4;
    pub const ZF: u32 = 1 << 6;
    pub const SF: u32 = 1 << 7;
    pub const TF: u32 = 1 << 8;
    pub const IF: u32 = 1 << 9;
    pub const DF: u32 = 1 << 10;
    pub const OF: u32 = 1 << 11;
    pub const IOPL: u32 = 3 << 12;
    pub const NT: u32 = 1 << 14;
    pub const RF: u32 = 1 << 16;
    pub const VM: u32 = 1 << 17;
    pub const AC: u32 = 1 << 18;
    pub const VIF: u32 = 1 << 19;
    pub const VIP: u32 = 1 << 20;
    pub const ID: u32 = 1 << 21;
    /// The six arithmetic flags.
    pub const ARITH: u32 = CF | PF | AF | ZF | SF | OF;
    /// What `popf` may change in user mode (CPL 3, IOPL 0): not IF, IOPL,
    /// VM, RF, VIF, VIP.
    pub const USER_POPF: u32 = ARITH | TF | DF | NT | AC | ID;
}

/// General register numbers, as ModRM encodes them.
pub mod reg {
    pub const EAX: usize = 0;
    pub const ECX: usize = 1;
    pub const EDX: usize = 2;
    pub const EBX: usize = 3;
    pub const ESP: usize = 4;
    pub const EBP: usize = 5;
    pub const ESI: usize = 6;
    pub const EDI: usize = 7;
    /// R8-R15 (64-bit mode) follow: 8..=15.
    pub const R8: usize = 8;
    pub const R11: usize = 11;
}

/// An operand size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    B = 1,
    W = 2,
    D = 4,
    /// 64-bit operands (long mode, #1322).
    Q = 8,
}

impl Size {
    #[inline(always)]
    pub fn bytes(self) -> usize {
        self as usize
    }
    #[inline(always)]
    pub fn bits(self) -> u32 {
        (self as u32) * 8
    }
    #[inline(always)]
    pub fn mask(self) -> u64 {
        match self {
            Size::B => 0xFF,
            Size::W => 0xFFFF,
            Size::D => 0xFFFF_FFFF,
            Size::Q => u64::MAX,
        }
    }
    #[inline(always)]
    pub fn sign(self) -> u64 {
        1u64 << (self.bits() - 1)
    }
    /// `value` (of this size) sign-extended to 64 bits.
    #[inline(always)]
    pub fn sext(self, value: u64) -> u64 {
        let shift = 64 - self.bits();
        (((value << shift) as i64) >> shift) as u64
    }
}

/// The CPU's mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// 32-bit protected mode, flat segments but FS and GS (a WOW64 or
    /// Windows 9x/NT x86 program).
    Protected32,
    /// 64-bit mode (#1322): a 64-bit Windows program. REX, RIP-relative
    /// addressing, 64-bit stack and branches; the segment bases but FS's
    /// and GS's are 0; addresses must be canonical.
    Long64,
}

/// Segment registers, in the order the `sreg` field of ModRM numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seg {
    Es = 0,
    Cs = 1,
    Ss = 2,
    Ds = 3,
    Fs = 4,
    Gs = 5,
}

/// Why [`Cpu::run`] or [`Cpu::step`] stopped.
///
/// Faults leave the CPU as at the start of the instruction (EIP at it);
/// traps (`Interrupt`, `Debug`, `Breakpoint`, `Sysenter`, `Syscall`) leave
/// EIP after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// `int n` (`CD n`), `into` with OF set (4). EIP after the instruction.
    /// OTW's import thunks are `int 0x80`, its callback return `int 0x81`
    /// (see the crate's documentation).
    Interrupt(u8),
    /// `#DB`: `int1` (`F1`; not `CD 01`, which goes through the gate as any
    /// `int n`, #2437), or an instruction that began with the trap flag on
    /// is done (its single step); EIP after it.
    Debug,
    /// `int3` (`CC`); EIP after it (Windows reports EIP - 1).
    Breakpoint,
    /// `sysenter`; EIP after it.
    Sysenter,
    /// `syscall` (64-bit mode); RIP after it, RCX = that RIP, R11 =
    /// RFLAGS, as the CPU leaves them before it enters the kernel.
    Syscall,
    /// `hlt`: privileged in user mode (Windows: a privileged-instruction
    /// exception); EIP at it.
    Halt,
    /// `#UD`: an opcode no CPU of the kind reported runs (`ud2`, `lock`
    /// where it is not allowed, a register where memory must be, ...).
    InvalidOpcode,
    /// `#DE`: division by zero, or a quotient too big.
    DivideError,
    /// `#BR`: `bound` out of range.
    BoundRange,
    /// `#GP`: a privileged instruction (`cli`, `in`, `mov cr0`, `swapgs`,
    /// `sysret`, ...), an instruction longer than 15 bytes, or (64-bit
    /// mode) a non-canonical address or branch target.
    GeneralProtection,
    /// `#SS`: a stack reference (push, pop, an operand based on RSP or
    /// RBP) at a non-canonical address (64-bit mode).
    StackFault,
    /// `#PF`: an access the memory refused.
    PageFault(Fault),
    /// `#MF`: an unmasked x87 exception was pending at this waiting x87
    /// or MMX instruction (or `fwait`); EIP at it, FSW tells which.
    FloatingPoint,
    /// `#XM`: an SSE instruction met an unmasked exception; EIP at it,
    /// its destination unwritten, MXCSR's flags tell which.
    SimdFloatingPoint,
    /// An instruction a CPU runs that the interpreter does not have yet
    /// (far transfers, ...); EIP at it.
    Unsupported,
    /// [`Cpu::run`]'s instruction budget is spent; EIP at the next one.
    Limit,
}

/// What the embedder answers for instructions that ask about the machine.
#[derive(Clone, Copy)]
pub struct Config {
    /// `cpuid`: (EAX, ECX) in, (EAX, EBX, ECX, EDX) out.
    pub cpuid: fn(u32, u32) -> [u32; 4],
    /// ... in 64-bit mode (an x64 program's processor).
    pub cpuid64: fn(u32, u32) -> [u32; 4],
    /// `rdtsc`: the time stamp counter; given the instructions retired.
    pub rdtsc: fn(u64) -> u64,
}

impl Default for Config {
    fn default() -> Self {
        Config { cpuid: default_cpuid, cpuid64: x64_cpuid, rdtsc: |retired| retired }
    }
}

/// The processor's signature (CPUID leaf 1's EAX): family 15, model 4,
/// stepping 10, as Windows on ARM's x86 emulation tells a 32-bit program
/// (#1339); GetSystemInfo's level and revision say the same.
pub const SIGNATURE: u32 = 0x0000_0F4A;

/// CPUID leaf 0's vendor, as Windows on ARM's x86 emulation says it
/// (EBX, EDX, ECX: "Virtual CPU ", #1339).
pub const VENDOR: &[u8; 12] = b"Virtual CPU ";

/// The brand string of leaves 0x80000002-4: Windows on ARM's emulation's
/// ("Virtual CPU" right-aligned in 47 characters, then the clock: "...
/// Virtual CPU @ 3.19GHz", #1339), without a clock the interpreter does
/// not know.
pub const BRAND: &[u8; 48] = b"                                    Virtual CPU\0";

/// CPUID as the interpreter can back it: Windows on ARM's emulated
/// processor (its vendor, signature and brand string, #1339) with the
/// FPU, TSC, CMPXCHG8B, CMOV, MMX, FXSAVE, SSE, SSE2, SSE3, SSSE3,
/// SSE4.1, SSE4.2 and POPCNT (#1330), and nothing it does not run (no
/// MONITOR, AVX or later, which Windows' emulation partly has).
pub const fn default_cpuid(leaf: u32, _subleaf: u32) -> [u32; 4] {
    const FPU: u32 = 1 << 0;
    const TSC: u32 = 1 << 4;
    const CX8: u32 = 1 << 8;
    const CMOV: u32 = 1 << 15;
    const MMX: u32 = 1 << 23;
    const FXSR: u32 = 1 << 24;
    const SSE: u32 = 1 << 25;
    const SSE2: u32 = 1 << 26;
    // Leaf 1 ECX.
    const SSE3: u32 = 1 << 0;
    const SSSE3: u32 = 1 << 9;
    const SSE41: u32 = 1 << 19;
    const SSE42: u32 = 1 << 20;
    const POPCNT: u32 = 1 << 23;
    const fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }
    match leaf {
        0 => [1, word(VENDOR, 0), word(VENDOR, 8), word(VENDOR, 4)],
        1 => [SIGNATURE, 0, SSE3 | SSSE3 | SSE41 | SSE42 | POPCNT, FPU | TSC | CX8 | CMOV | MMX | FXSR | SSE | SSE2],
        0x8000_0000 => [0x8000_0004, word(VENDOR, 0), word(VENDOR, 8), word(VENDOR, 4)],
        0x8000_0002..=0x8000_0004 => {
            let at = (leaf - 0x8000_0002) as usize * 16;
            [word(BRAND, at), word(BRAND, at + 4), word(BRAND, at + 8), word(BRAND, at + 12)]
        }
        _ => [0; 4],
    }
}

/// The signature an x64 program is told of (CPUID leaf 1's EAX): family
/// 21 (0xF + 6), model 0, stepping 1, as Windows on ARM's x64 emulation
/// says it (#1345); GetSystemInfo's level 21 and revision 1 follow.
pub const SIGNATURE64: u32 = 0x0060_0F01;

/// The vendor Windows on ARM's x64 emulation gives (#1345).
pub const VENDOR64: &[u8; 12] = b"AuthenticAMD";

/// CPUID for an x64 program (64-bit mode): Windows on ARM's emulated x64
/// processor's vendor, signature and brand string (#1345) with what the
/// interpreter runs in 64-bit mode: [`default_cpuid`]'s features,
/// CMPXCHG16B, and in leaf 0x80000001 LAHF/SAHF, PREFETCHW, SYSCALL and
/// long mode (not Windows' AVX, NX or RDTSCP).
pub const fn x64_cpuid(leaf: u32, subleaf: u32) -> [u32; 4] {
    const CX16: u32 = 1 << 13;
    const LAHF: u32 = 1 << 0;
    const PREFETCHW: u32 = 1 << 8;
    const SYSCALL: u32 = 1 << 11;
    const LM: u32 = 1 << 29;
    const fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }
    let x86 = default_cpuid(leaf, subleaf);
    match leaf {
        0 => [x86[0], word(VENDOR64, 0), word(VENDOR64, 8), word(VENDOR64, 4)],
        1 => [SIGNATURE64, 0, CX16 | x86[2], x86[3]],
        0x8000_0000 => [x86[0], word(VENDOR64, 0), word(VENDOR64, 8), word(VENDOR64, 4)],
        0x8000_0001 => [SIGNATURE64, 0, LAHF | PREFETCHW, SYSCALL | LM],
        _ => x86,
    }
}

/// One x86 CPU (a guest thread's).
#[derive(Clone)]
pub struct Cpu {
    /// General registers: EAX..EDI as [`reg`] numbers them (R8-R15 for
    /// 64-bit mode). In 32-bit mode the upper halves stay zero.
    pub gpr: [u64; 16],
    /// EIP (RIP).
    pub rip: u64,
    /// EFLAGS; bit 1 is always set.
    pub eflags: u32,
    /// Selectors, by [`Seg`].
    pub selector: [u16; 6],
    /// Segment bases, by [`Seg`]: zero but FS's and GS's in 32-bit mode.
    /// Loading a selector does not change them; the embedder sets them.
    pub base: [u64; 6],
    pub mode: Mode,
    pub config: Config,
    /// Instructions run (a `rep` instruction counts once per step).
    pub retired: u64,
    /// x87, MMX and SSE state (#1321).
    pub ext: Extended,
}

impl Default for Cpu {
    fn default() -> Self {
        Cpu {
            gpr: [0; 16],
            rip: 0,
            eflags: flags::RESERVED1 | flags::IF,
            selector: [0; 6],
            base: [0; 6],
            mode: Mode::Protected32,
            config: Config::default(),
            retired: 0,
            ext: Extended::default(),
        }
    }
}

impl Cpu {
    pub fn new() -> Self {
        Self::default()
    }

    /// A 32-bit register.
    #[inline(always)]
    pub fn r32(&self, index: usize) -> u32 {
        self.gpr[index] as u32
    }

    #[inline(always)]
    pub fn set_r32(&mut self, index: usize, value: u32) {
        self.gpr[index] = value as u64;
    }

    /// EIP.
    #[inline(always)]
    pub fn eip(&self) -> u32 {
        self.rip as u32
    }

    /// Whether `cond` (the low nibble of `jcc`/`setcc`/`cmovcc`) holds.
    #[inline(always)]
    pub fn condition(&self, cond: u8) -> bool {
        use flags::*;
        let f = self.eflags;
        let result = match cond >> 1 {
            0 => f & OF != 0,
            1 => f & CF != 0,
            2 => f & ZF != 0,
            3 => f & (CF | ZF) != 0,
            4 => f & SF != 0,
            5 => f & PF != 0,
            6 => (f & SF != 0) != (f & OF != 0),
            _ => f & ZF != 0 || ((f & SF != 0) != (f & OF != 0)),
        };
        result != (cond & 1 != 0)
    }
}

/// The fault of a failed access, as an exit.
impl From<Fault> for Exit {
    #[inline(always)]
    fn from(fault: Fault) -> Self {
        Exit::PageFault(fault)
    }
}
