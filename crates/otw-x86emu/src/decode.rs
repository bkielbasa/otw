//! Fetching, prefixes, ModRM/SIB and operands: what every instruction
//! shares; [`Cpu::step`] and [`Cpu::run`].

use crate::long::{canonical, canonical_span};
use crate::memory::Memory;
use crate::state::{flags, reg, Cpu, Exit, Mode, Seg, Size};

/// How many iterations of a `rep` instruction one step does before it
/// gives the embedder a turn (EIP stays at the instruction: it goes on
/// where it was, as after an interrupt on a CPU).
pub(crate) const REP_CHUNK: u32 = 4096;

/// The longest instruction a CPU takes; a longer one is `#GP`.
const MAX_LENGTH: u8 = 15;

/// One instruction being decoded and run.
pub(crate) struct Insn {
    /// EIP of its first byte.
    pub start: u64,
    /// Its bytes fetched so far.
    buf: [u8; 16],
    /// How many of `buf` are fetched, and how many decoded.
    have: u8,
    pub len: u8,
    pub opsize: Size,
    pub addrsize: Size,
    /// A segment override prefix.
    pub seg: Option<Seg>,
    /// The last of F2/F3 (`repne`/`rep`, or SSE's mandatory prefix), or 0.
    pub rep: u8,
    pub lock: bool,
    /// Whether 66 was seen (SSE's mandatory prefix, #1321).
    pub prefix66: bool,
    /// 64-bit mode.
    pub long: bool,
    /// The REX prefix (40-4F) right before the opcode, or 0 (64-bit
    /// mode; a REX followed by another prefix is ignored).
    pub rex: u8,
    /// The opcode byte (the second for `0F xx`, with `map0f` set): what a
    /// RIP-relative operand needs to know how many immediate bytes follow.
    pub op: u8,
    pub map0f: bool,
    /// 64-bit mode: the ModRM operand is in SS (a non-canonical address
    /// is `#SS`, not `#GP`).
    pub mem_ss: bool,
    /// The ModRM byte, once read.
    pub modrm: u8,
    /// A memory operand's effective address (its offset in the segment).
    pub ea: u64,
    /// Where the instruction goes, when not to the next one.
    pub branch: Option<u64>,
    /// Set by `rep` string instructions: their registers are committed
    /// iteration by iteration and are not put back on a fault.
    pub committed: bool,
    /// A locked instruction whose step did not take place
    /// ([`Memory::lock_end`] false): it runs again from the start.
    pub again: bool,
}

/// An operand: a register (its ModRM number) or a linear address.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Loc {
    Reg(u8),
    Mem(u64),
}

/// The CPU, its memory and the instruction being run.
pub(crate) struct Exec<'a, M: Memory> {
    pub cpu: &'a mut Cpu,
    pub mem: &'a mut M,
    pub i: Insn,
}

impl Cpu {
    /// Runs one instruction. `Err` is an exit: see [`Exit`] for where it
    /// leaves EIP.
    pub fn step<M: Memory>(&mut self, mem: &mut M) -> Result<(), Exit> {
        let start = self.rip;
        let long = self.mode == Mode::Long64;
        // What a fault puts back: R8-R15 only in 64-bit mode, where they
        // can change (#1340: this copy is a cost of every instruction).
        let saved_low: [u64; 8] = self.gpr[..8].try_into().unwrap();
        let saved_high: [u64; 8] = if long { self.gpr[8..].try_into().unwrap() } else { [0; 8] };
        let saved_flags = self.eflags;
        let (result, committed) = loop {
            let mut exec = Exec { cpu: self, mem: &mut *mem, i: Insn::new(start, long) };
            let result = exec.execute();
            if !exec.i.again {
                break (result, exec.i.committed);
            }
            // Another CPU changed a locked instruction's operand: it runs
            // again on what is there now, as if it had not started.
            self.restore_gpr(&saved_low, &saved_high, long);
            self.eflags = saved_flags;
            self.rip = start;
        };
        match result {
            Ok(()) => {
                self.retired += 1;
                // The trap flag on as the instruction began (set by popf
                // only from the instruction after it): the single step's
                // #DB once it is done, as `int1`'s (#1562).
                if saved_flags & flags::TF != 0 {
                    return Err(Exit::Debug);
                }
                Ok(())
            }
            Err(exit @ (Exit::Interrupt(_) | Exit::Debug | Exit::Breakpoint | Exit::Sysenter | Exit::Syscall)) => {
                self.retired += 1;
                Err(exit)
            }
            Err(exit) => {
                if !committed {
                    self.restore_gpr(&saved_low, &saved_high, long);
                    self.eflags = saved_flags;
                }
                self.rip = start;
                Err(exit)
            }
        }
    }

    #[inline(always)]
    fn restore_gpr(&mut self, low: &[u64; 8], high: &[u64; 8], long: bool) {
        self.gpr[..8].copy_from_slice(low);
        if long {
            self.gpr[8..].copy_from_slice(high);
        }
    }

    /// Runs until an exit, at most `budget` instructions
    /// ([`Exit::Limit`] then).
    pub fn run<M: Memory>(&mut self, mem: &mut M, budget: u64) -> Exit {
        for _ in 0..budget {
            if let Err(exit) = self.step(mem) {
                return exit;
            }
        }
        Exit::Limit
    }
}

impl Insn {
    #[inline(always)]
    fn new(start: u64, long: bool) -> Self {
        Insn {
            start,
            buf: [0; 16],
            have: 0,
            len: 0,
            opsize: Size::D,
            addrsize: if long { Size::Q } else { Size::D },
            seg: None,
            rep: 0,
            lock: false,
            prefix66: false,
            long,
            rex: 0,
            op: 0,
            map0f: false,
            mem_ss: false,
            modrm: 0,
            ea: 0,
            branch: None,
            committed: false,
            again: false,
        }
    }
}

impl<M: Memory> Exec<'_, M> {
    /// Decodes and runs the instruction at EIP.
    fn execute(&mut self) -> Result<(), Exit> {
        self.fetch_first()?;
        let op = self.prefixes()?;
        self.i.op = op;
        if self.i.lock {
            if !self.lockable(op)? {
                return Err(Exit::InvalidOpcode);
            }
            self.mem.lock_begin();
            let result = self.op(op);
            self.lock_end();
            result?;
        } else {
            self.op(op)?;
        }
        self.cpu.rip = match self.i.branch {
            Some(target) => target,
            None => self.next_ip(),
        };
        Ok(())
    }

    /// The end of a locked instruction: one whose step did not take place
    /// runs again ([`Memory::lock_end`]).
    #[inline(always)]
    pub fn lock_end(&mut self) {
        if !self.mem.lock_end() {
            self.i.again = true;
        }
    }

    /// Reads the prefixes; the first opcode byte.
    fn prefixes(&mut self) -> Result<u8, Exit> {
        loop {
            let b = self.byte()?;
            if self.i.long {
                if b & 0xF0 == 0x40 {
                    // REX; the last one counts.
                    self.i.rex = b;
                    continue;
                }
                if matches!(b, 0x26 | 0x2E | 0x36 | 0x3E | 0x64 | 0x65 | 0x66 | 0x67 | 0xF0 | 0xF2 | 0xF3) {
                    // Only right before the opcode: one followed by
                    // another prefix is ignored.
                    self.i.rex = 0;
                }
                if b == 0x67 {
                    // 32-bit addresses here.
                    self.i.addrsize = Size::D;
                    continue;
                }
            }
            match b {
                0x26 => self.i.seg = Some(Seg::Es),
                0x2E => self.i.seg = Some(Seg::Cs),
                0x36 => self.i.seg = Some(Seg::Ss),
                0x3E => self.i.seg = Some(Seg::Ds),
                0x64 => self.i.seg = Some(Seg::Fs),
                0x65 => self.i.seg = Some(Seg::Gs),
                0x66 => {
                    self.i.prefix66 = true;
                    self.i.opsize = Size::W;
                }
                0x67 => self.i.addrsize = Size::W,
                0xF0 => self.i.lock = true,
                0xF2 | 0xF3 => self.i.rep = b,
                _ => {
                    // REX.W: 64-bit operands, whatever a 66 said.
                    if self.i.rex & 8 != 0 {
                        self.i.opsize = Size::Q;
                    }
                    return Ok(b);
                }
            }
        }
    }

    /// Whether `lock` may prefix this instruction: the read-modify-write
    /// forms with a memory destination.
    fn lockable(&mut self, op: u8) -> Result<bool, Exit> {
        let (op2, modrm) = if op == 0x0F { (self.peek(0)?, self.peek(1)?) } else { (0, self.peek(0)?) };
        let memory = modrm < 0xC0;
        let r = (modrm >> 3) & 7;
        let form = match op {
            0x0F => match op2 {
                0xAB | 0xB3 | 0xBB | 0xB0 | 0xB1 | 0xC0 | 0xC1 => true,
                0xBA => r >= 5,
                0xC7 => r == 1,
                _ => false,
            },
            0x00..=0x3F => op & 7 < 2 && op >> 3 != 7,
            0x80..=0x83 => r != 7,
            0x86 | 0x87 => true,
            0xF6 | 0xF7 => r == 2 || r == 3,
            0xFE => r < 2,
            0xFF => r < 2,
            _ => false,
        };
        Ok(form && memory)
    }

    /// EIP after the bytes decoded so far.
    #[inline(always)]
    pub fn next_ip(&self) -> u64 {
        let ip = self.i.start.wrapping_add(self.i.len as u64);
        if self.i.long {
            ip
        } else {
            ip & 0xFFFF_FFFF
        }
    }

    /// Goes to `target` (an offset in CS) after this instruction; a
    /// 16-bit operand size cuts it to 16 bits. In 64-bit mode a
    /// non-canonical target is `#GP` at the branch (as Intel's CPUs do).
    #[inline(always)]
    pub fn jump(&mut self, target: u64) -> Result<(), Exit> {
        if self.i.long {
            if !canonical(target) {
                return Err(Exit::GeneralProtection);
            }
            self.i.branch = Some(target);
        } else {
            let mask = if self.i.opsize == Size::W { 0xFFFF } else { 0xFFFF_FFFF };
            self.i.branch = Some(target & mask);
        }
        Ok(())
    }

    /// The next instruction byte.
    #[inline(always)]
    pub fn byte(&mut self) -> Result<u8, Exit> {
        if self.i.len >= self.i.have {
            self.refill()?;
        }
        let b = self.i.buf[self.i.len as usize];
        self.i.len += 1;
        Ok(b)
    }

    /// The byte `ahead` bytes after the next, not consumed.
    pub fn peek(&mut self, ahead: u8) -> Result<u8, Exit> {
        while self.i.len + ahead >= self.i.have {
            self.refill()?;
        }
        Ok(self.i.buf[(self.i.len + ahead) as usize])
    }

    /// The instruction's first bytes, as many as the embedder gives of
    /// the longest instruction's 15 (#1340: every instruction starts here,
    /// so with no call and no copy of a size known only at run time).
    #[inline(always)]
    fn fetch_first(&mut self) -> Result<(), Exit> {
        let at = if self.i.long {
            if !canonical(self.i.start) {
                return Err(Exit::GeneralProtection);
            }
            self.i.start
        } else {
            (self.cpu.base[Seg::Cs as usize] + self.i.start) & 0xFFFF_FFFF
        };
        let n = self.mem.fetch_window(at, &mut self.i.buf)?;
        debug_assert!(n > 0);
        self.i.have = n.clamp(1, MAX_LENGTH as usize) as u8;
        Ok(())
    }

    /// The bytes after those fetched so far (an instruction that runs into
    /// the next page).
    #[cold]
    fn refill(&mut self) -> Result<(), Exit> {
        if self.i.have >= MAX_LENGTH {
            return Err(Exit::GeneralProtection);
        }
        let at = if self.i.long {
            let at = self.i.start.wrapping_add(self.i.have as u64);
            if !canonical(at) {
                return Err(Exit::GeneralProtection);
            }
            at
        } else {
            (self.cpu.base[Seg::Cs as usize] + self.i.start + self.i.have as u64) & 0xFFFF_FFFF
        };
        let have = self.i.have as usize;
        let n = self.mem.fetch(at, &mut self.i.buf[have..MAX_LENGTH as usize])?;
        debug_assert!(n > 0);
        self.i.have += n.max(1) as u8;
        Ok(())
    }

    #[inline(always)]
    pub fn imm8(&mut self) -> Result<u64, Exit> {
        Ok(self.byte()? as u64)
    }

    /// An 8-bit immediate, sign-extended to `size`.
    #[inline(always)]
    pub fn imm8s(&mut self, size: Size) -> Result<u64, Exit> {
        Ok(Size::B.sext(self.byte()? as u64) & size.mask())
    }

    #[inline(always)]
    pub fn imm16(&mut self) -> Result<u64, Exit> {
        let lo = self.byte()? as u64;
        Ok(lo | (self.byte()? as u64) << 8)
    }

    #[inline(always)]
    pub fn imm32(&mut self) -> Result<u64, Exit> {
        let lo = self.imm16()?;
        Ok(lo | self.imm16()? << 16)
    }

    /// An immediate of `size` (32 bits for 64-bit operands, sign-extended).
    #[inline(always)]
    pub fn imm(&mut self, size: Size) -> Result<u64, Exit> {
        match size {
            Size::B => self.imm8(),
            Size::W => self.imm16(),
            Size::D => self.imm32(),
            Size::Q => Ok(Size::D.sext(self.imm32()?)),
        }
    }

    /// A relative branch's displacement of `size` (8 bits, or the
    /// operand size), sign-extended.
    #[inline(always)]
    pub fn rel(&mut self, size: Size) -> Result<u64, Exit> {
        let value = match size {
            Size::B => self.imm8()?,
            Size::W => self.imm16()?,
            _ => self.imm32()?,
        };
        Ok(size.sext(value))
    }

    /// The ModRM `reg` field's three bits: a group's `/n`, a segment
    /// register, an x87 or MMX register (REX.R does not extend them).
    #[inline(always)]
    pub fn reg_field(&self) -> u8 {
        (self.i.modrm >> 3) & 7
    }

    /// The ModRM `reg` field as a general (or XMM) register: 0-15, REX.R
    /// its fourth bit.
    #[inline(always)]
    pub fn reg_r(&self) -> u8 {
        ((self.i.modrm >> 3) & 7) | (self.i.rex & 4) << 1
    }

    /// REX.B as a register number's fourth bit (8 or 0).
    #[inline(always)]
    pub fn rex_b(&self) -> u8 {
        (self.i.rex & 1) << 3
    }

    /// Reads ModRM (and SIB and displacement): the r/m operand. A
    /// register is 0-15 (REX.B its fourth bit).
    #[inline(always)]
    pub fn modrm(&mut self) -> Result<Loc, Exit> {
        let m = self.byte()?;
        self.i.modrm = m;
        if m >= 0xC0 {
            return Ok(Loc::Reg((m & 7) | self.rex_b()));
        }
        let (offset, seg) = self.effective(m)?;
        self.i.ea = offset;
        if self.i.long {
            // Not checked here: a non-canonical address faults when it
            // is accessed (`check_at`), after the decoder's `#UD`s, and
            // not for an operand nothing accesses (prefetch).
            let seg = self.seg_or(seg);
            self.i.mem_ss = seg == Seg::Ss;
            let base = match seg {
                Seg::Fs | Seg::Gs => self.cpu.base[seg as usize],
                _ => 0,
            };
            return Ok(Loc::Mem(base.wrapping_add(offset)));
        }
        // (32-bit mode: any override counts, the length does not matter.)
        Ok(Loc::Mem(self.linear_in(self.i.seg.unwrap_or(seg), offset, 1)?))
    }

    /// In 64-bit mode, `#GP` (`#SS` for a stack-segment operand) if any
    /// of the `len` bytes of the ModRM operand at linear address `at` is
    /// not canonical (#1335: the last byte too). Every access to an
    /// address from [`Exec::modrm`] goes through this (`load`, `store`,
    /// `get_rmw` do it); the others were checked whole by
    /// [`Exec::linear_in`], so this passes for them.
    #[inline(always)]
    pub fn check_at(&self, at: u64, len: usize) -> Result<(), Exit> {
        if self.i.long && !canonical_span(at, len as u64) {
            return Err(if self.i.mem_ss { Exit::StackFault } else { Exit::GeneralProtection });
        }
        Ok(())
    }

    /// Reads ModRM and wants memory (`#UD` for a register).
    #[inline(always)]
    pub fn modrm_mem(&mut self) -> Result<u64, Exit> {
        match self.modrm()? {
            Loc::Mem(at) => Ok(at),
            Loc::Reg(_) => Err(Exit::InvalidOpcode),
        }
    }

    /// The segment of an access whose default segment is `seg`: the
    /// override's. In 64-bit mode only an FS or GS override counts: the
    /// CPUs ignore ES, CS, SS and DS prefixes there, for the fault too
    /// (`ds:[rbp]` past the canonical range is `#SS`, `ss:[rcx]` and
    /// `ss: lodsq` are `#GP`; measured on Windows x64, #1335).
    #[inline(always)]
    pub fn seg_or(&self, seg: Seg) -> Seg {
        match self.i.seg {
            Some(s) if !self.i.long || matches!(s, Seg::Fs | Seg::Gs) => s,
            _ => seg,
        }
    }

    /// The linear address of an access of `len` bytes at `offset` in the
    /// override segment or `seg` ([`Exec::seg_or`]).
    #[inline(always)]
    pub fn linear(&self, seg: Seg, offset: u64, len: usize) -> Result<u64, Exit> {
        self.linear_in(self.seg_or(seg), offset, len)
    }

    /// The linear address of an access of `len` bytes at `offset` in
    /// `seg` (no override). In 64-bit mode only FS and GS have a base,
    /// and all `len` bytes must be canonical (#1335): `#SS` for the stack
    /// segment, `#GP` for the others.
    #[inline(always)]
    pub fn linear_in(&self, seg: Seg, offset: u64, len: usize) -> Result<u64, Exit> {
        if !self.i.long {
            return Ok((self.cpu.base[seg as usize].wrapping_add(offset)) & 0xFFFF_FFFF);
        }
        let at = match seg {
            Seg::Fs | Seg::Gs => self.cpu.base[seg as usize].wrapping_add(offset),
            _ => offset,
        };
        if canonical_span(at, len as u64) {
            Ok(at)
        } else if seg == Seg::Ss {
            Err(Exit::StackFault)
        } else {
            Err(Exit::GeneralProtection)
        }
    }

    /// The effective address (offset) of a memory ModRM `m`, and its
    /// default segment (SS when based on ESP/EBP or BP).
    pub fn effective(&mut self, m: u8) -> Result<(u64, Seg), Exit> {
        if self.i.long {
            return self.effective64(m);
        }
        if self.i.addrsize == Size::W {
            return self.effective16(m);
        }
        let mode = m >> 6;
        let rm = m & 7;
        let mut seg = Seg::Ds;
        let mut ea: u64;
        if rm == 4 {
            let sib = self.byte()?;
            let base = sib & 7;
            let index = (sib >> 3) & 7;
            ea = if base == 5 && mode == 0 {
                self.imm32()?
            } else {
                if base == reg::ESP as u8 || base == reg::EBP as u8 {
                    seg = Seg::Ss;
                }
                self.cpu.gpr[base as usize]
            };
            if index != 4 {
                ea = ea.wrapping_add(self.cpu.gpr[index as usize] << (sib >> 6));
            }
        } else if rm == 5 && mode == 0 {
            return Ok((self.imm32()?, Seg::Ds));
        } else {
            if rm == reg::EBP as u8 {
                seg = Seg::Ss;
            }
            ea = self.cpu.gpr[rm as usize];
        }
        match mode {
            1 => ea = ea.wrapping_add(self.imm8s(Size::D)?),
            2 => ea = ea.wrapping_add(self.imm32()?),
            _ => {}
        }
        Ok((ea & 0xFFFF_FFFF, seg))
    }

    /// 16-bit addressing (a 67 prefix): BX/BP + SI/DI + disp16.
    fn effective16(&mut self, m: u8) -> Result<(u64, Seg), Exit> {
        let mode = m >> 6;
        let rm = m & 7;
        let g = |r: usize| self.cpu.gpr[r] & 0xFFFF;
        let (mut ea, seg) = match rm {
            0 => (g(reg::EBX) + g(reg::ESI), Seg::Ds),
            1 => (g(reg::EBX) + g(reg::EDI), Seg::Ds),
            2 => (g(reg::EBP) + g(reg::ESI), Seg::Ss),
            3 => (g(reg::EBP) + g(reg::EDI), Seg::Ss),
            4 => (g(reg::ESI), Seg::Ds),
            5 => (g(reg::EDI), Seg::Ds),
            6 if mode == 0 => (0, Seg::Ds),
            6 => (g(reg::EBP), Seg::Ss),
            _ => (g(reg::EBX), Seg::Ds),
        };
        match mode {
            0 if rm == 6 => ea = self.imm16()?,
            1 => ea = ea.wrapping_add(self.imm8s(Size::W)?),
            2 => ea = ea.wrapping_add(self.imm16()?),
            _ => {}
        }
        Ok((ea & 0xFFFF, seg))
    }

    /// A register of `size` by its number (0-15). Bytes 4-7 are AH-BH
    /// without a REX prefix, SPL-DIL with one.
    #[inline(always)]
    pub fn reg(&self, r: u8, size: Size) -> u64 {
        let r = r as usize;
        match size {
            Size::B if (4..8).contains(&r) && self.i.rex == 0 => (self.cpu.gpr[r - 4] >> 8) & 0xFF,
            _ => self.cpu.gpr[r] & size.mask(),
        }
    }

    /// Writes a register: a 32-bit value zero-extends, 8 and 16 bits merge.
    #[inline(always)]
    pub fn set_reg(&mut self, r: u8, size: Size, value: u64) {
        let r = r as usize;
        let high_byte = (4..8).contains(&r) && self.i.rex == 0;
        let g = &mut self.cpu.gpr;
        match size {
            Size::B if high_byte => g[r - 4] = (g[r - 4] & !0xFF00) | (value & 0xFF) << 8,
            Size::B => g[r] = (g[r] & !0xFF) | (value & 0xFF),
            Size::W => g[r] = (g[r] & !0xFFFF) | (value & 0xFFFF),
            Size::D => g[r] = value & 0xFFFF_FFFF,
            Size::Q => g[r] = value,
        }
    }

    #[inline(always)]
    pub fn load(&mut self, at: u64, size: Size) -> Result<u64, Exit> {
        self.check_at(at, size.bytes())?;
        let mut b = [0u8; 8];
        self.mem.read(at, &mut b[..size.bytes()])?;
        Ok(u64::from_le_bytes(b))
    }

    #[inline(always)]
    pub fn store(&mut self, at: u64, size: Size, value: u64) -> Result<(), Exit> {
        self.check_at(at, size.bytes())?;
        self.mem.write(at, &value.to_le_bytes()[..size.bytes()])?;
        Ok(())
    }

    #[inline(always)]
    pub fn get(&mut self, loc: Loc, size: Size) -> Result<u64, Exit> {
        match loc {
            Loc::Reg(r) => Ok(self.reg(r, size)),
            Loc::Mem(at) => self.load(at, size),
        }
    }

    /// Reads a read-modify-write destination (a fault is a write fault).
    #[inline(always)]
    pub fn get_rmw(&mut self, loc: Loc, size: Size) -> Result<u64, Exit> {
        match loc {
            Loc::Reg(r) => Ok(self.reg(r, size)),
            Loc::Mem(at) => {
                self.check_at(at, size.bytes())?;
                let mut b = [0u8; 8];
                self.mem.read_for_write(at, &mut b[..size.bytes()])?;
                Ok(u64::from_le_bytes(b))
            }
        }
    }

    #[inline(always)]
    pub fn set(&mut self, loc: Loc, size: Size, value: u64) -> Result<(), Exit> {
        match loc {
            Loc::Reg(r) => {
                self.set_reg(r, size, value);
                Ok(())
            }
            Loc::Mem(at) => self.store(at, size, value),
        }
    }

    /// What ESP/RSP and the stack's offsets wrap at.
    #[inline(always)]
    pub fn sp_mask(&self) -> u64 {
        if self.i.long {
            u64::MAX
        } else {
            0xFFFF_FFFF
        }
    }

    /// ESP + `delta`, wrapped.
    #[inline(always)]
    pub fn sp_plus(&self, delta: u64) -> u64 {
        self.cpu.gpr[reg::ESP].wrapping_add(delta) & self.sp_mask()
    }

    /// The stack's linear address of `len` bytes at ESP + `delta` (in
    /// 64-bit mode `#SS` unless all are canonical).
    #[inline(always)]
    fn stack_at(&self, delta: u64, len: usize) -> Result<u64, Exit> {
        self.linear_in(Seg::Ss, self.sp_plus(delta), len)
    }

    #[inline(always)]
    pub fn push(&mut self, value: u64, size: Size) -> Result<(), Exit> {
        let delta = (size.bytes() as u64).wrapping_neg();
        let at = self.stack_at(delta, size.bytes())?;
        self.store(at, size, value)?;
        self.cpu.gpr[reg::ESP] = self.sp_plus(delta);
        Ok(())
    }

    #[inline(always)]
    pub fn pop(&mut self, size: Size) -> Result<u64, Exit> {
        let at = self.stack_at(0, size.bytes())?;
        let value = self.load(at, size)?;
        self.cpu.gpr[reg::ESP] = self.sp_plus(size.bytes() as u64);
        Ok(value)
    }

    /// Reads `buf.len()` bytes at ESP + `delta` (`popa`, `ret`).
    pub fn stack_read(&mut self, delta: u64, buf: &mut [u8]) -> Result<(), Exit> {
        let at = self.stack_at(delta, buf.len())?;
        self.mem.read(at, buf).map_err(Exit::from)
    }

    /// Writes bytes at ESP + `delta` (`pusha`).
    pub fn stack_write(&mut self, delta: u64, data: &[u8]) -> Result<(), Exit> {
        let at = self.stack_at(delta, data.len())?;
        self.mem.write(at, data).map_err(Exit::from)
    }

    #[inline(always)]
    pub fn cf(&self) -> u64 {
        (self.cpu.eflags & flags::CF) as u64
    }

    /// Sets the six arithmetic flags to `f`.
    #[inline(always)]
    pub fn set_arith(&mut self, f: u32) {
        self.cpu.eflags = (self.cpu.eflags & !flags::ARITH) | f;
    }

    /// Sets the flags of `mask` to those of `f`.
    #[inline(always)]
    pub fn set_flags(&mut self, mask: u32, f: u32) {
        self.cpu.eflags = (self.cpu.eflags & !mask) | (f & mask);
    }
}
