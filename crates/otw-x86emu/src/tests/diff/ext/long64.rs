//! x87, MMX, SSE and SSE2 in 64-bit mode (#1331) against Unicorn in
//! 64-bit mode: every form of the 32-bit harness (`ext`) with random REX
//! prefixes: XMM8-15 as `reg` and r/m, R8-R15 as general operands, REX.W
//! (cvtsi2ss/sd, cvt(t)ss/sd2si, movd/movq, pextrw, pinsrw, movmskps,
//! pmovmskb, movnti take 64-bit registers or memory with it), x87 and MMX
//! register numbers with REX.B or REX.R set (they take the low three
//! bits), the groups' `/n` with REX.R. Memory operands are RIP-relative
//! (an imm8 after them included), on any of the sixteen bases with REX.B,
//! through a SIB with REX.X, absolute, with a 32-bit address (67, garbage
//! in the base's upper half), through FS, under ignored segment prefixes,
//! or at a non-canonical address. fxsave/fxrstor run with and without
//! REX.W (XMM8-15 in the image), fnstenv/fnsave/fldenv/frstor in 64-bit
//! mode; maskmovq/maskmovdqu store at RDI (EDI with 67, FS too).
//! Then short sequences mix the integer forms (`long64`) with the MMX,
//! SSE and SSE2 moves, conversions and integer forms.
//!
//! Not compared: what `ext` lists (the same bytes of the images, now
//! with REX.W's 64-bit FIP and FDP in bytes 8-23) and what `long64`
//! lists (a non-canonical operand: ours `#GP`/`#SS` passes against
//! anything Unicorn does). Besides, where QEMU 5 differs from the CPUs:
//! - fnsave and frstor with REX.W (QEMU puts the registers at offset
//!   56, `14 << data32`; the CPUs ignore REX.W, measured): never
//!   generated;
//! - which byte of an x87 store into a page it may not write faults
//!   (QEMU stores fbstp's and fnsave's from their last byte): any
//!   address in the operand passes.
//! The `ext_long` tests pin those by hand, and what QEMU does not model
//! at all: the alignment `#GP`, the FIP/FDP fields of the images.

use std::format;
use std::string::String;
use std::vec::Vec;

use super::super::forms::Form;
use super::super::long64::{compare, generate as generate_int, random_state, run_ours_with, Oracle, Outcome, State};
use super::super::{forms, forms_more, Rng, CODE_AT, FS_BASE, REGIONS};
use super::{compare_ext, enable_fpu, generate as generate32, get_ext, image_ignored, k, lanes128, no_double_nans, put_ext, sse_forms, x, x87_forms, Lanes, Mt, XAfter, XForm, XState, XM};

/// The bytes of a memory operand (the 32-bit harness's sizes).
fn operand_size(form: &XForm) -> u64 {
    match form.mem {
        Mt::F32 | Mt::I32 | Mt::M32 => 4,
        Mt::F64 | Mt::I64 | Mt::M64 => 8,
        Mt::F80 | Mt::Bcd => 10,
        Mt::I16 => 2,
        Mt::M128 => 16,
        Mt::Image(n) => n as u64,
    }
}

/// A non-canonical address `at` turns into (bit 47 or 63 flipped).
fn non_canonical(rng: &mut Rng, at: u64) -> u64 {
    at ^ rng.pick(&[1u64 << 63, 1 << 47, 0xFFFF_0000_0000_0000])
}

/// The ModRM operand's bytes for an access at linear `t`: into `tail`
/// (ModRM, SIB, displacement), the registers it needs into `state`, the
/// prefixes (segment, 67) into `prefixes`, REX.B and REX.X into `rex`.
/// The position of a RIP-relative displacement in `tail`, and the offset
/// it must reach.
fn address(rng: &mut Rng, state: &mut State, rex: &mut u8, prefixes: &mut Vec<u8>, tail: &mut Vec<u8>, reg: u8, t: u64, seq: bool) -> Option<(usize, u64)> {
    let fs = rng.chance(10);
    if fs {
        prefixes.push(0x64);
    } else if rng.chance(12) {
        // Ignored in 64-bit mode, for a non-canonical operand's #GP/#SS
        // too (measured, #1335).
        prefixes.push(rng.pick(&[0x26, 0x2E, 0x36, 0x3E]));
    }
    let off = if fs { t.wrapping_sub(FS_BASE) } else { t };
    let a32 = !fs && rng.chance(15);
    if a32 {
        prefixes.push(0x67);
    }
    // A register value that makes `value + rest` reach `off`.
    let mut wild = !seq && !a32 && rng.chance(6);
    let mut base_value = |rng: &mut Rng, rest: u64| {
        let v = off.wrapping_sub(rest);
        if a32 {
            (rng.next() << 32) | (v & 0xFFFF_FFFF)
        } else if wild {
            wild = false;
            non_canonical(rng, v)
        } else {
            v
        }
    };
    let roll = rng.below(100);
    let roll = if seq { roll % 70 } else { roll };
    match roll {
        0..=34 => {
            // RIP-relative.
            tail.push(reg << 3 | 5);
            let at = tail.len();
            tail.extend_from_slice(&[0; 4]);
            return Some((at, off));
        }
        35..=49 => {
            // Absolute: SIB without base or index (REX.X: R12 the index).
            tail.push(reg << 3 | 4);
            tail.push(0x25);
            if *rex & 2 != 0 {
                state.regs[12] = if a32 { rng.next() << 32 } else { 0 };
            }
            tail.extend_from_slice(&(off as u32).to_le_bytes());
        }
        50..=79 => {
            // [base + disp8] (not RSP or R12: they need a SIB).
            let b = rng.pick(&[0u8, 1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 13, 14, 15]);
            *rex = (*rex & !1) | b >> 3;
            let disp = rng.next() as u8;
            state.regs[b as usize] = base_value(rng, disp as i8 as i64 as u64);
            tail.push(0x40 | reg << 3 | (b & 7));
            tail.push(disp);
        }
        _ => {
            // [base + index * scale + disp32], REX.B and REX.X.
            let b = rng.below(16) as u8;
            let i = if rng.chance(20) {
                4
            } else {
                loop {
                    let i = rng.below(16) as u8;
                    if i != 4 && i != b {
                        break i;
                    }
                }
            };
            let s = rng.below(4) as u8;
            let disp = rng.below(0x200) as i64 - 0x100;
            let iv = if i == 4 { 0 } else { rng.below(0x40) };
            if i != 4 {
                state.regs[i as usize] = iv;
            }
            *rex = (*rex & !3) | (b >> 3) | (i >> 3) << 1;
            state.regs[b as usize] = base_value(rng, (disp as u64).wrapping_add(iv << s));
            tail.push(0x80 | reg << 3 | 4);
            tail.push(s << 6 | (i & 7) << 3 | (b & 7));
            tail.extend_from_slice(&(disp as i32).to_le_bytes());
        }
    }
    None
}

/// One case of `form` in 64-bit mode into `state` (registers, the
/// operand's bytes, the code at `at`); `seq`: for a sequence (no
/// non-canonical operands, addresses no register holds most of the time).
pub(crate) fn generate64(form: &XForm, rng: &mut Rng, state: &mut State, at: u64, seq: bool) -> XState {
    // The 32-bit case: the extended state, the operand, the opcode bytes.
    let (s32, mut xs) = generate32(form, rng);
    for i in 8..16 {
        xs.ext.xmm[i] = lanes128(rng, form);
    }
    let mut c = &s32.code[..];
    if c[0] == 0x64 {
        c = &c[1..];
    }
    let n = form.op.len();
    let op = &c[..n];
    let modrm32 = if c.len() > n { Some(c[n]) } else { None };
    let imm = if form.imm { Some(c[c.len() - 1]) } else { None };
    let lead = op.iter().take_while(|b| matches!(b, 0x66 | 0xF2 | 0xF3)).count();

    let mut rex = if rng.chance(80) { 0x40 | rng.below(16) as u8 } else { 0 };
    // (QEMU 5 puts the registers of fnsave and frstor with REX.W at 56,
    // `14 << data32`; the CPUs ignore REX.W there.)
    if op[0] == 0xDD && matches!(modrm32.map(|m| (m >> 3) & 7), Some(4 | 6)) {
        rex &= !8;
    }
    let float = form.lanes == Lanes::Float && form.kind & k::MMX == 0;
    let lane = if form.kind & k::PD != 0 { 64 } else { 32 };
    let mut prefixes = Vec::new();
    let mut tail = Vec::new();
    let mut rip = None;
    match (modrm32, xs.target) {
        (Some(m), Some(t)) => {
            let reg = (m >> 3) & 7;
            // The value the 32-bit case chose for its XMM `reg` goes
            // where REX.R sends it (it has no NaN where the operand has).
            if float && rex & 4 != 0 {
                xs.ext.xmm.swap(reg as usize, reg as usize + 8);
            }
            let size = operand_size(form);
            for (i, &(start, len, _)) in REGIONS.iter().enumerate() {
                for a in t..t + size {
                    if a >= start && a < start + len {
                        state.memory[i][(a - start) as usize] = s32.memory[i][(a - start) as usize];
                    }
                }
            }
            rip = address(rng, state, &mut rex, &mut prefixes, &mut tail, reg, t, seq);
        }
        (Some(m), None) => {
            tail.push(m);
            if float {
                let d = (((m >> 3) & 7) | (rex & 4) << 1) as usize;
                let s = ((m & 7) | (rex & 1) << 3) as usize;
                xs.ext.xmm[s] = no_double_nans(xs.ext.xmm[d], xs.ext.xmm[s], lane);
            }
        }
        (None, _) => {}
    }
    if form.kind & k::STRINGS != 0 {
        // pcmpestri/m: lengths whose upper half is the lower's sign
        // (QEMU 5.0 reads EAX/EDX with REX.W too; the CPUs RAX/RDX, which
        // `measured_sse4` replays).
        for r in [0, 2] {
            if rng.chance(75) {
                state.regs[r] = super::string_length(rng) as u64;
            }
            state.regs[r] = super::not_min(state.regs[r] as u32 as i32 as i64 as u64);
        }
    }
    if form.kind & k::EDI_DATA != 0 {
        // maskmovq/maskmovdqu: DS:RDI (EDI with 67, FS with 64).
        let t = s32.regs[7] as u64;
        let roll = rng.below(100);
        state.regs[7] = match roll {
            0..=14 => {
                prefixes.push(0x67);
                rng.next() << 32 | t
            }
            15..=24 => {
                prefixes.push(0x64);
                t.wrapping_sub(FS_BASE)
            }
            25..=29 if !seq => {
                if rng.chance(50) {
                    prefixes.push(0x36);
                }
                non_canonical(rng, t)
            }
            _ => t,
        };
    }
    for i in (1..prefixes.len()).rev() {
        prefixes.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let mut code = prefixes;
    code.extend_from_slice(&op[..lead]);
    if rex != 0 {
        code.push(rex);
    }
    code.extend_from_slice(&op[lead..]);
    let tail_at = code.len();
    code.extend_from_slice(&tail);
    if let Some(i) = imm {
        code.push(i);
    }
    if let Some((pos, off)) = rip {
        let end = at + code.len() as u64;
        let disp = off.wrapping_sub(end) as i64;
        assert!(disp == disp as i32 as i64, "RIP-relative reach");
        code[tail_at + pos..tail_at + pos + 4].copy_from_slice(&(disp as i32).to_le_bytes());
    }
    state.code = code;
    state.code_at = at;
    xs
}

/// Runs `cases` cases of each form in 64-bit mode; panics listing the
/// first differences. The number of cases that ran to their end.
pub(crate) fn check_xforms64(forms: &[XForm], cases: usize, seed: u64) -> usize {
    let mut oracle = Oracle::new();
    enable_fpu(&mut oracle.uc);
    let mut rng = Rng::new(seed);
    let mut failures = Vec::new();
    let mut done = 0;
    for form in forms {
        let mut failed = 0;
        for _ in 0..cases {
            let mut state = random_state(&mut rng);
            let xs = generate64(form, &mut rng, &mut state, CODE_AT, false);
            let (mut ours, cpu) = run_ours_with(&state, false, oracle.selectors, |cpu| cpu.ext = xs.ext.clone());
            let xo = XAfter::of(&cpu);
            put_ext(&mut oracle.uc, &xs.ext, 16);
            let mut theirs = oracle.run(&state, false);
            let xt = get_ext(&oracle.uc, 16);
            if let (Outcome::Fault(a, k), Outcome::Fault(b, l), Some(t)) = (ours.outcome, theirs.outcome, xs.target) {
                let span = t..t + operand_size(form);
                if k == l && span.contains(&a) && span.contains(&b) {
                    theirs.outcome = ours.outcome;
                }
            }
            if let (Mt::Image(n), Some(at)) = (form.mem, xs.target) {
                for (i, &(start, len, _)) in REGIONS.iter().enumerate() {
                    for off in 0..n {
                        let a = at + off as u64;
                        if a >= start && a < start + len && image_ignored(n, off) {
                            ours.memory[i][(a - start) as usize] = theirs.memory[i][(a - start) as usize];
                        }
                    }
                }
            }
            if ours.outcome == Outcome::Done {
                done += 1;
            }
            let undef = if form.kind & k::FCOMI != 0 { crate::flags::OF | crate::flags::SF | crate::flags::AF } else { 0 };
            let mut why = Vec::new();
            if let Some(w) = compare(&state, &ours, &theirs, undef, true, false) {
                why.push(w);
            }
            if ours.outcome == Outcome::Done && theirs.outcome == Outcome::Done {
                why.extend(compare_ext(form, &xo, &xt, super::Outcome::Done));
            }
            if !why.is_empty() {
                failed += 1;
                if failed <= 3 && failures.len() < 40 {
                    failures.push(format!("{}: {:02X?}:\n    {}", form.name, state.code, why.join("\n    ")));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
    done
}

/// Random sequences of `len` instructions, integer forms and SSE forms
/// mixed, in 64-bit mode.
pub(crate) fn check_sequences64(ints: &[Form], sses: &[XForm], sequences: usize, len: usize, seed: u64) {
    let mut oracle = Oracle::new();
    enable_fpu(&mut oracle.uc);
    let mut rng = Rng::new(seed);
    let mut failures = Vec::new();
    for _ in 0..sequences {
        let mut state = random_state(&mut rng);
        let mut code = Vec::new();
        let mut ext = None;
        let (mut undef, mut kinds) = (0, 0);
        let mut names: Vec<String> = Vec::new();
        for _ in 0..len {
            let at = CODE_AT + code.len() as u64;
            let mut one = state.clone();
            if rng.chance(50) {
                let form = &ints[rng.below(ints.len() as u64) as usize];
                generate_int(form, &mut rng, &mut one, Some(at));
                undef |= form.undef;
                names.push(form.name.clone());
            } else {
                let form = &sses[rng.below(sses.len() as u64) as usize];
                let xs = generate64(form, &mut rng, &mut one, at, true);
                ext.get_or_insert(xs.ext);
                kinds |= form.kind & k::MMX;
                names.push(form.name.clone());
            }
            state.regs = one.regs;
            state.memory = one.memory;
            code.extend_from_slice(&one.code);
        }
        let ext = ext.unwrap_or_default();
        state.code = code;
        state.code_at = CODE_AT;
        let (ours, cpu) = run_ours_with(&state, true, oracle.selectors, |cpu| cpu.ext = ext.clone());
        put_ext(&mut oracle.uc, &ext, 16);
        let theirs = oracle.run(&state, true);
        let mut why = Vec::new();
        if let Some(w) = compare(&state, &ours, &theirs, undef, true, false) {
            why.push(w);
        }
        if ours.outcome == Outcome::Done && theirs.outcome == Outcome::Done {
            let all = x("sequence", &[], XM::None, Mt::M32, kinds);
            why.extend(compare_ext(&all, &XAfter::of(&cpu), &get_ext(&oracle.uc, 16), super::Outcome::Done));
        }
        if !why.is_empty() && failures.len() < 20 {
            failures.push(format!("{names:?}: {}", why.join("\n    ")));
        }
    }
    assert!(failures.is_empty(), "{} differences:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn x87_agrees_with_unicorn_in_64_bit_mode() {
    let mut forms = x87_forms::arithmetic();
    forms.extend(x87_forms::moves());
    forms.extend(x87_forms::control());
    let done = check_xforms64(&forms, 12, 301);
    assert!(done > forms.len() * 8, "enough cases ran to their end: {done}");
    check_xforms64(&x87_forms::transcendental(), 12, 302);
}

#[test]
fn sse_floating_point_agrees_with_unicorn_in_64_bit_mode() {
    let mut forms = sse_forms::float_arith();
    forms.extend(sse_forms::conversions());
    forms.extend(sse_forms::float_moves());
    let done = check_xforms64(&forms, 14, 303);
    assert!(done > forms.len() * 9, "enough cases ran to their end: {done}");
}

#[test]
fn mmx_and_sse2_integer_agree_with_unicorn_in_64_bit_mode() {
    let mut forms = sse_forms::integer();
    forms.extend(sse_forms::integer_moves());
    let done = check_xforms64(&forms, 10, 304);
    assert!(done > forms.len() * 6, "enough cases ran to their end: {done}");
}

/// Integer and SSE instructions mixed: the general registers an SSE form
/// reads or writes (cvtsi2sd, cvttsd2si, movd, movq, pextrw, pinsrw,
/// movmskps), flags from comiss between integer ones, memory both write.
#[test]
fn integer_and_sse_sequences_agree_with_unicorn_in_64_bit_mode() {
    let gone = |form: &Form| crate::long::invalid_in_long(form.op[0]) || form.op[0] & 0xF0 == 0x40;
    let mut ints = forms::arithmetic();
    ints.extend(forms::shifts());
    ints.extend(forms_more::bits());
    ints.extend(forms_more::moves());
    ints.retain(|form| form.straight() && !gone(form) && form.undef & !crate::flags::AF == 0);
    // Moves, conversions, comparisons and integer forms: no two NaN
    // operands of one lane can meet in them (QEMU picks the other).
    let mut sses = sse_forms::conversions();
    sses.extend(sse_forms::float_moves());
    sses.extend(sse_forms::integer());
    sses.extend(sse_forms::integer_moves());
    sses.extend(sse_forms::float_arith().into_iter().filter(|form| form.name.contains("comis")));
    check_sequences64(&ints, &sses, 300, 6, 305);
}
