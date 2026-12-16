//! Walking the kernel's own stack when it stops (#28).
//!
//! The x86_64 kernel is a PE image with Windows x64 unwind data (its
//! `.pdata`/`.xdata`, `-C force-unwind-tables`): the walk is
//! RtlVirtualUnwind's, done on the kernel's memory as it is. Frame
//! pointers would not do there: on Win64 LLVM sets RBP to an offset into
//! the frame (`lea rbp, [rsp+N]`), so the saved RBP is not where RBP
//! points. The ARM64 kernel keeps the frame record chain (X29 at the
//! saved X29/X30 pair, as the Windows ARM64 ABI asks).
//!
//! Every read goes through [`Peek`], which the kernel limits to memory
//! that is certainly there (its image and the stack), so a broken stack
//! ends the walk instead of faulting the crash screen itself.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Memory the walk may read: `false` for an address it must not touch.
pub trait Peek {
    fn peek(&self, at: u64, out: &mut [u8]) -> bool;

    fn u8_at(&self, at: u64) -> Option<u8> {
        let mut b = [0u8; 1];
        self.peek(at, &mut b).then_some(b[0])
    }

    fn u16_at(&self, at: u64) -> Option<u16> {
        let mut b = [0u8; 2];
        self.peek(at, &mut b).then(|| u16::from_le_bytes(b))
    }

    fn u32_at(&self, at: u64) -> Option<u32> {
        let mut b = [0u8; 4];
        self.peek(at, &mut b).then(|| u32::from_le_bytes(b))
    }

    fn u64_at(&self, at: u64) -> Option<u64> {
        let mut b = [0u8; 8];
        self.peek(at, &mut b).then(|| u64::from_le_bytes(b))
    }
}

/// A PE image in memory, as far as the walk needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub base: u64,
    pub size: u64,
    /// The exception directory (`.pdata`): RVA and size.
    pub pdata: (u32, u32),
    /// The COFF header's TimeDateStamp: which build this is (the symbol
    /// file names it too).
    pub timestamp: u32,
}

impl Image {
    /// The image at `base`, from its headers.
    pub fn from_headers(memory: &dyn Peek, base: u64) -> Option<Image> {
        if memory.u16_at(base)? != 0x5A4D {
            return None;
        }
        let pe = base + memory.u32_at(base + 0x3C)? as u64;
        if memory.u32_at(pe)? != 0x0000_4550 {
            return None;
        }
        let timestamp = memory.u32_at(pe + 8)?;
        let optional = pe + 24;
        // PE32+ only (both kernels are).
        if memory.u16_at(optional)? != 0x20B {
            return None;
        }
        let size = memory.u32_at(optional + 56)? as u64;
        let directories = memory.u32_at(optional + 108)?;
        let pdata = if directories > 3 { (memory.u32_at(optional + 112 + 24)?, memory.u32_at(optional + 112 + 28)?) } else { (0, 0) };
        Some(Image { base, size, pdata, timestamp })
    }

    pub fn contains(&self, address: u64) -> bool {
        address >= self.base && address - self.base < self.size
    }

    /// The RUNTIME_FUNCTION (its address) of the x64 function at `rva`.
    pub fn function_x64(&self, memory: &dyn Peek, rva: u32) -> Option<u64> {
        let count = (self.pdata.1 / 12) as u64;
        let table = self.base + self.pdata.0 as u64;
        let (mut low, mut high) = (0u64, count);
        while low < high {
            let middle = (low + high) / 2;
            let entry = table + middle * 12;
            let begin = memory.u32_at(entry)?;
            let end = memory.u32_at(entry + 4)?;
            if rva < begin {
                high = middle;
            } else if rva >= end {
                low = middle + 1;
            } else {
                return Some(entry);
            }
        }
        None
    }
}

/// The x64 registers a walk follows: RAX..R15 in the CPU's numbering
/// (RSP is 4, RBP 5), and RIP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Regs64 {
    pub gpr: [u64; 16],
    pub rip: u64,
}

const RSP: usize = 4;
const UNW_FLAG_CHAININFO: u8 = 4;

/// Undo the frame of the function `regs.rip` is in (RtlVirtualUnwind
/// without handlers). `first`: the frame where the stop came (its RIP may
/// be inside the prolog); the others are return addresses, past it.
/// `None` when the frame cannot be undone.
pub fn unwind_x64(memory: &dyn Peek, image: &Image, regs: &mut Regs64, first: bool) -> Option<()> {
    // A return address may be just past the function's end (a call that
    // never returns): look up the call itself.
    let lookup = if first { regs.rip } else { regs.rip - 1 };
    let rva = u32::try_from(lookup.checked_sub(image.base)?).ok()?;
    let Some(mut function) = image.function_x64(memory, rva) else {
        // A leaf function (no frame, no unwind data): the return address
        // is on top.
        regs.rip = memory.u64_at(regs.gpr[RSP])?;
        regs.gpr[RSP] += 8;
        return Some(());
    };
    let mut machine_frame = false;
    let mut outermost = true;
    for _ in 0..32 {
        let begin = memory.u32_at(function)? as u64;
        let info = image.base + memory.u32_at(function + 8)? as u64;
        let header = memory.u8_at(info)?;
        let flags = header >> 3;
        let prolog = memory.u8_at(info + 1)? as u64;
        let count = memory.u8_at(info + 2)? as u64;
        let frame_byte = memory.u8_at(info + 3)?;
        let (frame_reg, frame_offset) = ((frame_byte & 0xF) as usize, (frame_byte >> 4) as u64 * 16);
        // Where the frame register points, less its offset: the stack
        // pointer after the fixed allocation.
        let frame = if frame_reg != 0 { regs.gpr[frame_reg].wrapping_sub(frame_offset) } else { regs.gpr[RSP] };
        // In the prolog of the function stopped in: only the codes of the
        // instructions already run apply.
        let done = if first && outermost && regs.rip >= image.base + begin && regs.rip < image.base + begin + prolog {
            regs.rip - image.base - begin
        } else {
            u64::MAX
        };
        let mut i = 0u64;
        while i < count {
            let code = info + 4 + i * 2;
            let offset = memory.u8_at(code)? as u64;
            let op_byte = memory.u8_at(code + 1)?;
            let (op, op_info) = (op_byte & 0xF, (op_byte >> 4) as usize);
            let slot = |n: u64| memory.u16_at(code + n * 2).map(u64::from);
            let slots = match op {
                1 if op_info == 0 => 2,
                1 => 3,
                4 | 8 => 2,
                5 | 9 => 3,
                _ => 1,
            };
            if done >= offset {
                match op {
                    // UWOP_PUSH_NONVOL
                    0 => {
                        regs.gpr[op_info] = memory.u64_at(regs.gpr[RSP])?;
                        regs.gpr[RSP] += 8;
                    }
                    // UWOP_ALLOC_LARGE
                    1 => regs.gpr[RSP] += if op_info == 0 { slot(1)? * 8 } else { slot(1)? | slot(2)? << 16 },
                    // UWOP_ALLOC_SMALL
                    2 => regs.gpr[RSP] += op_info as u64 * 8 + 8,
                    // UWOP_SET_FPREG
                    3 => regs.gpr[RSP] = frame,
                    // UWOP_SAVE_NONVOL(_FAR)
                    4 => regs.gpr[op_info] = memory.u64_at(frame + slot(1)? * 8)?,
                    5 => regs.gpr[op_info] = memory.u64_at(frame + (slot(1)? | slot(2)? << 16))?,
                    // UWOP_SAVE_XMM128(_FAR): not followed.
                    8 | 9 => {}
                    // UWOP_PUSH_MACHFRAME
                    10 => {
                        if op_info != 0 {
                            regs.gpr[RSP] += 8;
                        }
                        regs.rip = memory.u64_at(regs.gpr[RSP])?;
                        regs.gpr[RSP] = memory.u64_at(regs.gpr[RSP] + 24)?;
                        machine_frame = true;
                    }
                    _ => return None,
                }
            }
            i += slots;
        }
        if flags & UNW_FLAG_CHAININFO == 0 {
            break;
        }
        // The chained RUNTIME_FUNCTION, after the codes (an even count).
        function = info + 4 + ((count + 1) & !1) * 2;
        outermost = false;
    }
    if !machine_frame {
        regs.rip = memory.u64_at(regs.gpr[RSP])?;
        regs.gpr[RSP] += 8;
    }
    Some(())
}

/// The return addresses of the x64 stack from `regs` (its own RIP
/// first), at most `max`, while they are in the image and the stack
/// grows up.
pub fn walk_x64(memory: &dyn Peek, image: &Image, mut regs: Regs64, max: usize) -> Vec<u64> {
    let mut frames = Vec::new();
    let mut first = true;
    while frames.len() < max && image.contains(regs.rip) {
        frames.push(regs.rip);
        let sp = regs.gpr[RSP];
        if unwind_x64(memory, image, &mut regs, first).is_none() || regs.gpr[RSP] <= sp {
            break;
        }
        first = false;
    }
    frames
}

/// The return addresses of an ARM64 stack: `pc`, `lr` when the stop came
/// before the function saved it (`lr_live`), then each frame record's
/// (X29 points at the saved X29 and X30), at most `max`, while the
/// records are in order up the stack and the addresses in the image.
pub fn walk_frame_records(memory: &dyn Peek, image: &Image, pc: u64, lr: u64, fp: u64, lr_live: bool, max: usize) -> Vec<u64> {
    let mut frames = Vec::new();
    if image.contains(pc) {
        frames.push(pc);
    }
    if lr_live && image.contains(lr) && frames.len() < max {
        frames.push(lr);
    }
    let mut fp = fp;
    while frames.len() < max && fp != 0 && fp % 8 == 0 {
        let (Some(next), Some(ret)) = (memory.u64_at(fp), memory.u64_at(fp + 8)) else { break };
        if !image.contains(ret) {
            break;
        }
        frames.push(ret);
        if next <= fp {
            break;
        }
        fp = next;
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Memory of a few pieces at their addresses.
    #[derive(Default)]
    pub struct Pieces(pub Vec<(u64, Vec<u8>)>);

    impl Pieces {
        pub fn put(&mut self, at: u64, bytes: &[u8]) {
            for (start, data) in &mut self.0 {
                if at >= *start && at + bytes.len() as u64 <= *start + data.len() as u64 {
                    let from = (at - *start) as usize;
                    data[from..from + bytes.len()].copy_from_slice(bytes);
                    return;
                }
            }
            panic!("no piece at {at:#x}");
        }
        pub fn put32(&mut self, at: u64, value: u32) {
            self.put(at, &value.to_le_bytes());
        }
        pub fn put64(&mut self, at: u64, value: u64) {
            self.put(at, &value.to_le_bytes());
        }
    }

    impl Peek for Pieces {
        fn peek(&self, at: u64, out: &mut [u8]) -> bool {
            self.0.iter().any(|(start, data)| {
                if at >= *start && at + out.len() as u64 <= *start + data.len() as u64 {
                    let from = (at - *start) as usize;
                    out.copy_from_slice(&data[from..from + out.len()]);
                    true
                } else {
                    false
                }
            })
        }
    }

    const BASE: u64 = 0xFFFF_8000_0010_0000;
    const STACK: u64 = 0xFFFF_9000_0000_0000;

    /// An image with PE headers, a .pdata of `functions` (begin, end,
    /// unwind info RVA) and unwind infos written by the test.
    fn image(functions: &[(u32, u32, u32)]) -> (Pieces, Image) {
        let mut memory = Pieces::default();
        memory.0.push((BASE, vec![0; 0x10000]));
        memory.0.push((STACK, vec![0; 0x1000]));
        memory.put(BASE, &0x5A4Du16.to_le_bytes());
        memory.put32(BASE + 0x3C, 0x80);
        memory.put32(BASE + 0x80, 0x4550);
        memory.put32(BASE + 0x88, 0x1234_5678);
        memory.put(BASE + 0x98, &0x20Bu16.to_le_bytes());
        memory.put32(BASE + 0x98 + 56, 0x10000);
        memory.put32(BASE + 0x98 + 108, 16);
        memory.put32(BASE + 0x98 + 112 + 24, 0x8000);
        memory.put32(BASE + 0x98 + 112 + 28, functions.len() as u32 * 12);
        for (i, &(begin, end, info)) in functions.iter().enumerate() {
            let at = BASE + 0x8000 + i as u64 * 12;
            memory.put32(at, begin);
            memory.put32(at + 4, end);
            memory.put32(at + 8, info);
        }
        let image = Image::from_headers(&memory, BASE).unwrap();
        (memory, image)
    }

    #[test]
    fn the_headers_give_the_image_and_its_unwind_table() {
        let (_, image) = image(&[(0x1000, 0x1100, 0x9000)]);
        assert_eq!(image, Image { base: BASE, size: 0x10000, pdata: (0x8000, 12), timestamp: 0x1234_5678 });
        assert!(image.contains(BASE + 0xFFFF) && !image.contains(BASE + 0x10000) && !image.contains(BASE - 1));
    }

    #[test]
    fn a_function_is_found_by_any_address_in_it() {
        let (memory, image) = image(&[(0x1000, 0x1100, 0x9000), (0x1100, 0x1180, 0x9010), (0x2000, 0x2400, 0x9020)]);
        assert_eq!(image.function_x64(&memory, 0x1000), Some(BASE + 0x8000));
        assert_eq!(image.function_x64(&memory, 0x117F), Some(BASE + 0x800C));
        assert_eq!(image.function_x64(&memory, 0x23FF), Some(BASE + 0x8018));
        assert_eq!(image.function_x64(&memory, 0x1180), None);
        assert_eq!(image.function_x64(&memory, 0x10), None);
    }

    /// `outer` (push rbx; sub rsp, 0x20) calls `inner` (push rbp; push
    /// rsi; sub rsp, 0x28; lea rbp, [rsp+0x20]) which stopped; `outer`
    /// was called from `start`, a leaf with no unwind data.
    fn two_frames() -> (Pieces, Image, Regs64) {
        let (mut memory, image) = image(&[(0x1000, 0x1100, 0x9000), (0x2000, 0x2100, 0x9040)]);
        // inner: prolog 1 (push rbp) 2 (push rsi) 6 (sub rsp, 0x28)
        // 11 (lea rbp, [rsp+0x20]); codes in reverse order.
        let inner = BASE + 0x9000;
        memory.put(inner, &[1, 11, 4, 0x25]); // version 1, prolog 11, 4 codes, RBP at offset 2*16
        memory.put(inner + 4, &[11, 0x03, 6, 0x42, 2, 0x60, 1, 0x50]);
        let outer = BASE + 0x9040;
        memory.put(outer, &[1, 5, 2, 0]);
        memory.put(outer + 4, &[5, 0x32, 1, 0x30]);
        // The stack, from the top: inner's 0x28, rsi, rbp, the return to
        // outer; outer's 0x20, rbx, the return to the leaf caller.
        let sp = STACK + 0x100;
        memory.put64(sp + 0x28, 0x5151); // saved rsi
        memory.put64(sp + 0x30, 0xB0B0); // saved rbp
        memory.put64(sp + 0x38, BASE + 0x2050); // into outer
        memory.put64(sp + 0x40 + 0x20, 0xB1B1); // saved rbx
        memory.put64(sp + 0x40 + 0x28, BASE + 0x3010); // into start (leaf)
        memory.put64(sp + 0x40 + 0x30, BASE + 0x3333); // start's return
        let mut regs = Regs64 { rip: BASE + 0x1050, ..Regs64::default() };
        regs.gpr[RSP] = sp;
        regs.gpr[5] = sp + 0x20;
        (memory, image, regs)
    }

    #[test]
    fn the_x64_walk_undoes_each_frame_by_its_unwind_codes() {
        let (memory, image, regs) = two_frames();
        let mut step = regs;
        unwind_x64(&memory, &image, &mut step, true).unwrap();
        assert_eq!(step.rip, BASE + 0x2050);
        assert_eq!(step.gpr[RSP], STACK + 0x140);
        assert_eq!((step.gpr[5], step.gpr[6]), (0xB0B0, 0x5151));
        unwind_x64(&memory, &image, &mut step, false).unwrap();
        assert_eq!((step.rip, step.gpr[3], step.gpr[RSP]), (BASE + 0x3010, 0xB1B1, STACK + 0x170));
        // The leaf: its return address on top.
        assert_eq!(walk_x64(&memory, &image, regs, 16), vec![BASE + 0x1050, BASE + 0x2050, BASE + 0x3010, BASE + 0x3333]);
    }

    #[test]
    fn a_stop_in_the_prolog_undoes_only_what_ran() {
        let (mut memory, image, _) = two_frames();
        // Stopped after `push rbp; push rsi` (offset 2), before the sub.
        let sp = STACK + 0x200;
        memory.put64(sp, 0x5151);
        memory.put64(sp + 8, 0xB0B0);
        memory.put64(sp + 16, BASE + 0x2050);
        let mut regs = Regs64 { rip: BASE + 0x1002, ..Regs64::default() };
        regs.gpr[RSP] = sp;
        unwind_x64(&memory, &image, &mut regs, true).unwrap();
        assert_eq!((regs.rip, regs.gpr[RSP], regs.gpr[5], regs.gpr[6]), (BASE + 0x2050, sp + 24, 0xB0B0, 0x5151));
    }

    #[test]
    fn chained_unwind_info_is_followed() {
        let (mut memory, image) = image(&[(0x1000, 0x1100, 0x9000), (0x1100, 0x1200, 0x9080)]);
        memory.put(BASE + 0x9000, &[1, 1, 1, 0]);
        memory.put(BASE + 0x9004, &[1, 0x30, 0, 0]); // push rbx
        // The piece: no codes of its own, chained to the function.
        memory.put(BASE + 0x9080, &[1 | (UNW_FLAG_CHAININFO << 3), 0, 0, 0]);
        memory.put32(BASE + 0x9084, 0x1000);
        memory.put32(BASE + 0x9088, 0x1100);
        memory.put32(BASE + 0x908C, 0x9000);
        let sp = STACK + 0x300;
        memory.put64(sp, 0xB1B1);
        memory.put64(sp + 8, BASE + 0x4000);
        let mut regs = Regs64 { rip: BASE + 0x1150, ..Regs64::default() };
        regs.gpr[RSP] = sp;
        unwind_x64(&memory, &image, &mut regs, true).unwrap();
        assert_eq!((regs.rip, regs.gpr[3], regs.gpr[RSP]), (BASE + 0x4000, 0xB1B1, sp + 16));
    }

    #[test]
    fn a_machine_frame_continues_at_the_interrupted_code() {
        let (mut memory, image) = image(&[(0x1000, 0x1100, 0x9000)]);
        memory.put(BASE + 0x9000, &[1, 0, 1, 0]);
        memory.put(BASE + 0x9004, &[0, 0x1A]); // PUSH_MACHFRAME with an error code
        let sp = STACK + 0x400;
        memory.put64(sp + 8, BASE + 0x5000); // RIP
        memory.put64(sp + 8 + 24, STACK + 0x800); // RSP
        let mut regs = Regs64 { rip: BASE + 0x1010, ..Regs64::default() };
        regs.gpr[RSP] = sp;
        unwind_x64(&memory, &image, &mut regs, true).unwrap();
        assert_eq!((regs.rip, regs.gpr[RSP]), (BASE + 0x5000, STACK + 0x800));
    }

    #[test]
    fn the_walk_ends_at_a_broken_stack_or_an_address_outside_the_image() {
        let (memory, image, mut regs) = two_frames();
        // The stack and frame pointers where no memory is: the walk keeps
        // what it had.
        regs.gpr[RSP] = 0x10;
        regs.gpr[5] = 0x30;
        assert_eq!(walk_x64(&memory, &image, regs, 16), vec![BASE + 0x1050]);
        let (memory, image, regs) = two_frames();
        assert_eq!(walk_x64(&memory, &image, regs, 2).len(), 2);
        let outside = Regs64 { rip: 0x1000, ..regs };
        assert!(walk_x64(&memory, &image, outside, 16).is_empty());
    }

    #[test]
    fn frame_records_are_followed_up_the_stack() {
        let (mut memory, image) = image(&[]);
        let (a, b) = (STACK + 0x100, STACK + 0x180);
        memory.put64(a, b);
        memory.put64(a + 8, BASE + 0x2000);
        memory.put64(b, 0);
        memory.put64(b + 8, BASE + 0x3000);
        assert_eq!(walk_frame_records(&memory, &image, BASE + 0x1000, BASE + 0x1800, a, false, 16), vec![BASE + 0x1000, BASE + 0x2000, BASE + 0x3000]);
        assert_eq!(walk_frame_records(&memory, &image, BASE + 0x1000, BASE + 0x1800, a, true, 16), vec![BASE + 0x1000, BASE + 0x1800, BASE + 0x2000, BASE + 0x3000]);
        // A record pointing down the stack ends it (no loop).
        memory.put64(b, a);
        assert_eq!(walk_frame_records(&memory, &image, BASE + 0x1000, 0, a, false, 16).len(), 3);
        assert_eq!(walk_frame_records(&memory, &image, BASE + 0x1000, 0, a, false, 2).len(), 2);
    }
}
