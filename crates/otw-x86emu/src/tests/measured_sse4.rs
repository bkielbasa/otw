//! SSE3 to SSE4.2 against a CPU (#1330): what scripts/windows-oracle/
//! sse1330.c measured on Windows (run 51035374543 on an AMD EPYC 7763;
//! the Intel Xeon 6973P-C of that run and the Xeon Platinum 8573C of run
//! 51035035819 printed the same but for NaNs meeting in `dpps`, see
//! below), replayed on the interpreter in 64-bit mode:
//!
//! - the string compares: for each of pcmpestrm, pcmpestri, pcmpistrm,
//!   pcmpistri (and the explicit ones with REX.W) and every imm8, a hash
//!   of RCX, XMM0 and the flags over 24 cases the probe's generator made
//!   (here made again by the same xorshift);
//! - which forms take a misaligned memory operand and which are `#GP`;
//! - rounds, dot products and horizontal sums at their edges (DAZ,
//!   denormal products, NaNs), their results and MXCSR;
//! - whether the SSSE3 forms on MMX registers enter MMX mode.

use super::pure::{machine, CODE, DATA};
use crate::{reg, Exit, Mode};

const OUT: &str = include_str!("testdata/sse1330-windows.txt");

fn lines(kind: &str) -> impl Iterator<Item = std::vec::Vec<&'static str>> + '_ {
    OUT.lines().filter(move |l| l.split(' ').next() == Some(kind)).map(|l| l.split(' ').collect())
}

fn hex_bytes(s: &str) -> std::vec::Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// The probe's generator (xorshift64) and its operands.
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn string(&mut self) -> u128 {
        const BYTES: [u8; 8] = [0x61, 0x62, 0x63, 0x61, 0x62, 0x80, 0xFF, 0x00];
        const WORDS: [u16; 8] = [0x61, 0x62, 0x0161, 0x8000, 0x7FFF, 0xFFFF, 0x6100, 0];
        let mut v = [0u8; 16];
        match self.next() % 8 {
            0 => v.iter_mut().for_each(|b| *b = self.next() as u8),
            1..=3 => {
                for i in 0..8 {
                    let w = WORDS[(self.next() % 8) as usize];
                    v[2 * i..2 * i + 2].copy_from_slice(&w.to_le_bytes());
                }
            }
            _ => v.iter_mut().for_each(|b| *b = BYTES[(self.next() % 8) as usize]),
        }
        u128::from_le_bytes(v)
    }

    fn length(&mut self) -> u64 {
        const EDGES: [u64; 5] = [0x8000_0000, 0x8000_0000_0000_0000, 0xFFFF_FFFF_0000_0005, 16, 17];
        match self.next() % 4 {
            0 | 1 => ((self.next() % 41) as i64 - 20) as u64,
            2 => self.next(),
            _ => EDGES[(self.next() % 5) as usize],
        }
    }
}

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01B3);
    }
    h
}

/// Every imm8 of the four string compares (and two with REX.W) gives
/// the CPU's RCX, XMM0 and flags on the probe's 24 cases.
#[test]
fn string_compares_match_the_cpu_in_every_mode() {
    string_compares_match(|code, [a, b], [rax, rdx]| {
        let (mut cpu, mut mem) = machine(code);
        cpu.mode = Mode::Long64;
        cpu.ext.xmm[0] = a;
        cpu.ext.xmm[1] = b;
        cpu.gpr[reg::EAX] = rax;
        cpu.gpr[reg::EDX] = rdx;
        cpu.gpr[reg::ECX] = u64::MAX;
        cpu.step(&mut mem).unwrap();
        (cpu.gpr[reg::ECX], cpu.ext.xmm[0], cpu.eflags)
    });
}

/// ... and so does the emulator the runner runs programs with, OTW's copy
/// of Unicorn (#2698): it missed what begins at a string's end and goes
/// on after it ("equal ordered", a `strstr` across 16 bytes), took no
/// 64-bit lengths, and ran off its operands at a length of i32::MIN.
#[cfg(feature = "emulator")]
#[test]
fn the_runners_string_compares_match_the_cpu_in_every_mode() {
    use unicorn_engine::{Arch, Mode, Prot, RegisterX86 as Reg, Unicorn};
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    uc.mem_map(CODE, 0x1000, Prot::ALL).unwrap();
    string_compares_match(|code, [a, b], [rax, rdx]| {
        if uc.mem_read_as_vec(CODE, code.len()).unwrap() != code {
            uc.mem_write(CODE, code).unwrap();
            uc.ctl_remove_cache(CODE, CODE + 0x1000).unwrap();
        }
        uc.reg_write_long(Reg::XMM0, &a.to_le_bytes()).unwrap();
        uc.reg_write_long(Reg::XMM1, &b.to_le_bytes()).unwrap();
        uc.reg_write(Reg::RAX, rax).unwrap();
        uc.reg_write(Reg::RDX, rdx).unwrap();
        uc.reg_write(Reg::RCX, u64::MAX).unwrap();
        uc.emu_start(CODE, CODE + code.len() as u64, 0, 1).unwrap();
        let xmm0: [u8; 16] = uc.reg_read_long(Reg::XMM0).unwrap()[..16].try_into().unwrap();
        (uc.reg_read(Reg::RCX).unwrap(), u128::from_le_bytes(xmm0), uc.reg_read(Reg::EFLAGS).unwrap() as u32)
    });
}

/// Runs the probe's cases on `run` (code, XMM0 and XMM1, RAX and RDX:
/// RCX, XMM0 and EFLAGS after) and compares the hashes with the CPU's.
fn string_compares_match(mut run: impl FnMut(&[u8], [u128; 2], [u64; 2]) -> (u64, u128, u32)) {
    const VARIANTS: [(&str, u8, bool); 6] = [
        ("pcmpestrm", 0x60, false),
        ("pcmpestri", 0x61, false),
        ("pcmpistrm", 0x62, false),
        ("pcmpistri", 0x63, false),
        ("pcmpestrm.w", 0x60, true),
        ("pcmpestri.w", 0x61, true),
    ];
    let mut wrong = std::vec::Vec::new();
    let mut seen = 0;
    for line in lines("pcmp") {
        let v = VARIANTS.iter().position(|x| x.0 == line[1]).expect("a variant");
        let (_, op, w) = VARIANTS[v];
        let imm = u8::from_str_radix(line[2], 16).unwrap();
        let theirs = u64::from_str_radix(line[3], 16).unwrap();
        let mut code = std::vec![0x66];
        if w {
            code.push(0x48);
        }
        code.extend_from_slice(&[0x0F, 0x3A, op, 0xC1, imm]);
        let mut g = Gen(0x1330_0000 + v as u64 * 256 + imm as u64);
        let mut h = 0xCBF2_9CE4_8422_2325u64;
        for _ in 0..24 {
            let (a, b) = (g.string(), g.string());
            let (rax, rdx) = (g.length(), g.length());
            let (rcx, xmm0, eflags) = run(&code, [a, b], [rax, rdx]);
            h = fnv(h, &rcx.to_le_bytes());
            h = fnv(h, &xmm0.to_le_bytes());
            h = fnv(h, &(eflags & 0x8D5).to_le_bytes());
        }
        seen += 1;
        if h != theirs {
            wrong.push(std::format!("{} {imm:02x}", line[1]));
        }
    }
    assert_eq!(seen, 6 * 256);
    assert!(wrong.is_empty(), "{} modes differ: {wrong:?}", wrong.len());
}

/// A memory operand 1 past a 16-byte boundary: `#GP` (an access
/// violation on Windows) for the packed 128-bit forms, nothing for
/// movddup, lddqu, the MMX forms, pmovsx/zx, roundss, insertps, the
/// string compares, crc32.
#[test]
fn misaligned_operands_fault_as_on_the_cpu() {
    let mut seen = 0;
    for line in lines("align") {
        let code = hex_bytes(line[2]);
        let (mut cpu, mut mem) = machine(&code);
        cpu.mode = Mode::Long64;
        cpu.gpr[8] = DATA + 0x101;
        let r = cpu.step(&mut mem);
        let want = match line[3] {
            "00000000" => Ok(()),
            "c0000005" => Err(Exit::GeneralProtection),
            other => panic!("{other}"),
        };
        assert_eq!(r, want, "{}", line[1]);
        seen += 1;
    }
    assert!(seen >= 28, "{seen}");
}

/// Rounds, dot products and horizontal sums: XMM0 and MXCSR as the CPU
/// left them. `dpps` with NaN products: the AMD gives the first NaN in
/// the SDM's order, (p0 + p1) + (p2 + p3), in every lane, as OTW does;
/// both Intels sum each lane in its own order, the other product of its
/// pair first, then its pair before the other one (lane 0: (p1 + p0) +
/// (p3 + p2)), so `dpps.nans` came out 7fc00003 7fc00001 7fc00002
/// 7fc00002 and `dpps.nans2` 7fc00001 7fc00001 7fc00002 7fc00002 there.
/// The sums are the same numbers either way; only which NaN differs.
#[test]
fn rounds_dot_products_and_horizontal_sums_match_the_cpu() {
    let dwords = |s: &str| -> u128 { s.split(',').rev().fold(0, |v, d| v << 32 | u32::from_str_radix(d, 16).unwrap() as u128) };
    let mut seen = 0;
    for line in lines("fp") {
        // fp NAME BYTES a=.. b=.. mxcsr=.. -> r0 r1 r2 r3 mxcsr=..
        let code = hex_bytes(line[2]);
        let a = dwords(&line[3][2..]);
        let b = dwords(&line[4][2..]);
        let mxcsr = u32::from_str_radix(&line[5][6..], 16).unwrap();
        let want = dwords(&[line[7], line[8], line[9], line[10]].join(","));
        let want_mxcsr = u32::from_str_radix(&line[11][6..], 16).unwrap();
        let (mut cpu, mut mem) = machine(&code);
        cpu.mode = Mode::Long64;
        cpu.ext.xmm[0] = a;
        cpu.ext.xmm[1] = b;
        cpu.ext.mxcsr = mxcsr;
        cpu.step(&mut mem).unwrap_or_else(|e| panic!("{}: {e:?}", line[1]));
        let order = |v: u128| -> [u32; 4] { [v as u32, (v >> 32) as u32, (v >> 64) as u32, (v >> 96) as u32] };
        assert_eq!((order(cpu.ext.xmm[0]), cpu.ext.mxcsr), (order(want), want_mxcsr), "{}", line[1]);
        seen += 1;
    }
    assert!(seen >= 20, "{seen}");
}

/// Two `fld1`, then an MMX or SSSE3 form on MMX registers: TOP 0 and
/// every tag valid after each (QEMU 5.0 leaves the SSSE3 ones out).
#[test]
fn ssse3_forms_on_mmx_registers_enter_mmx_mode_as_on_the_cpu() {
    let mut seen = 0;
    for line in lines("mmx") {
        let insn = hex_bytes(match line[1] {
            "nop" => "90",
            "paddb" => "0ffcc1",
            "pshufb" => "0f3800c1",
            "phaddw" => "0f3801c1",
            "pabsb" => "0f381cc1",
            "palignr" => "0f3a0fc103",
            other => panic!("{other}"),
        });
        let mut code = std::vec![0xDB, 0xE3, 0xD9, 0xE8, 0xD9, 0xE8];
        code.extend_from_slice(&insn);
        let (mut cpu, mut mem) = machine(&code);
        cpu.mode = Mode::Long64;
        while cpu.rip < CODE + code.len() as u64 {
            cpu.step(&mut mem).unwrap();
        }
        let sw = u16::from_str_radix(&line[2][3..], 16).unwrap();
        let tw = u16::from_str_radix(&line[3][3..], 16).unwrap();
        assert_eq!((cpu.ext.fpu.status() & 0x3800, cpu.ext.fpu.tag_word()), (sw & 0x3800, tw), "{}", line[1]);
        seen += 1;
    }
    assert_eq!(seen, 6);
}
