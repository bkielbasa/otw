//! What the DBGHELP tests share: guest memory that records the callbacks
//! made, a process with images whose export tables are the probe's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::kernel::memory::{FullRegisters, Registers};
use crate::win32::{ApiContext, GuestMemory, LoadedModule};

/// The measured answers, kept (`dbg1613.c`, run 51344621535, Windows
/// Server 2025).
pub const X64: &str = include_str!("../testdata/dbg1613-x64-windows.txt");
pub const X86: &str = include_str!("../testdata/dbg1613-x86-windows.txt");
pub const DEBUG_X64: &str = include_str!("../testdata/dbg1613-debug-x64-windows.txt");
pub const DEBUG_X86: &str = include_str!("../testdata/dbg1613-debug-x86-windows.txt");

/// Whether Windows printed `line` (a line of the kept output).
pub fn measured(text: &str, line: &str) -> bool {
    text.lines().any(|l| l == line)
}

/// Memory anywhere, of a 32- or 64-bit process; the callbacks made, each
/// with the string its first argument points to then.
#[derive(Default)]
pub struct Memory {
    pub bytes: BTreeMap<u64, u8>,
    pub wide: bool,
    pub registers: Option<Registers>,
    pub full: Option<FullRegisters>,
    pub calls: Vec<(u64, Vec<u64>, String)>,
    /// What callbacks return, in turn (TRUE once these run out).
    pub answers: Vec<u64>,
}

impl Memory {
    pub fn new(wide: bool) -> Self {
        Self { wide, ..Self::default() }
    }

    fn string_at(&mut self, va: u64) -> String {
        // ANSI, or UTF-16 (an ASCII text's second byte is 0).
        let wide = self.byte(va) != 0 && self.byte(va + 1) == 0;
        let mut text = String::new();
        for i in 0..512u64 {
            let unit = if wide { u16::from_le_bytes([self.byte(va + i * 2), self.byte(va + i * 2 + 1)]) } else { u16::from(self.byte(va + i)) };
            if unit == 0 {
                break;
            }
            text.push(char::from_u32(u32::from(unit)).unwrap_or('?'));
        }
        text
    }

    fn byte(&self, va: u64) -> u8 {
        self.bytes.get(&va).copied().unwrap_or(0)
    }

    pub fn u64_at(&self, va: u64) -> u64 {
        u64::from_le_bytes(core::array::from_fn(|i| self.byte(va + i as u64)))
    }

    pub fn u32_at(&self, va: u64) -> u32 {
        u32::from_le_bytes(core::array::from_fn(|i| self.byte(va + i as u64)))
    }

    pub fn put(&mut self, va: u64, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
    }

    pub fn put32(&mut self, va: u64, value: u32) {
        self.put(va, &value.to_le_bytes());
    }

    pub fn put64(&mut self, va: u64, value: u64) {
        self.put(va, &value.to_le_bytes());
    }

    fn answer(&mut self) -> u64 {
        if self.answers.is_empty() { 1 } else { self.answers.remove(0) }
    }
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.put(u64::from(va), bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.byte(va + i)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.put(va, bytes);
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }
    fn registers(&mut self) -> Option<Registers> {
        self.registers.clone()
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        self.full.clone()
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let text = self.string_at(u64::from(args.first().copied().unwrap_or(0)));
        self.calls.push((u64::from(func), args.iter().map(|&a| u64::from(a)).collect(), text));
        Some(self.answer() as u32)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let text = self.string_at(args.first().copied().unwrap_or(0));
        self.calls.push((func, args.to_vec(), text));
        Some(self.answer())
    }
}

/// The probe's exports, as RVAs: probe_alpha, probe_beta 12 bytes on
/// (its size on x64, as measured), the walk functions, probe_data last.
pub const EXPORTS: &[(&str, u32)] = &[
    ("probe_alpha", 0x1010),
    ("probe_beta", 0x101C),
    ("probe_data", 0x4000),
    ("walk_f1", 0x1300),
    ("walk_f2", 0x1314),
    ("walk_f3", 0x1328),
];

pub const IMAGE_SIZE: u32 = 0x6000;
pub const TIME_STAMP: u32 = 0x5F00_1613;

/// A PE image at `base` with `exports` (any order) and, for x64, the
/// function table `pdata` (begin, end, unwind RVAs).
pub fn image(memory: &mut Memory, base: u64, x64: bool, exports: &[(&str, u32)], pdata: &[[u32; 3]]) {
    memory.put(base, b"MZ");
    memory.put32(base + 0x3C, 0x80);
    let pe = base + 0x80;
    memory.put(pe, b"PE\0\0");
    memory.put(pe + 4, &(if x64 { 0x8664u16 } else { 0x014C }).to_le_bytes());
    memory.put(pe + 6, &1u16.to_le_bytes());
    memory.put32(pe + 8, TIME_STAMP);
    let optional_size: u16 = if x64 { 240 } else { 224 };
    memory.put(pe + 20, &optional_size.to_le_bytes());
    let optional = pe + 24;
    memory.put(optional, &(if x64 { 0x020Bu16 } else { 0x010B }).to_le_bytes());
    memory.put32(optional + 56, IMAGE_SIZE);
    let (count, directories) = if x64 { (optional + 108, optional + 112) } else { (optional + 92, optional + 96) };
    memory.put32(count, 16);
    memory.put32(directories, 0x3000);
    memory.put32(directories + 4, 0x400);
    if !pdata.is_empty() {
        memory.put32(directories + 3 * 8, 0x3800);
        memory.put32(directories + 3 * 8 + 4, pdata.len() as u32 * 12);
        for (i, entry) in pdata.iter().enumerate() {
            for (j, value) in entry.iter().enumerate() {
                memory.put32(base + 0x3800 + i as u64 * 12 + j as u64 * 4, *value);
            }
        }
    }
    // One section: .text, at 0x1000 in memory, 0x400 in the file.
    let section = optional + u64::from(optional_size);
    memory.put(section, b".text\0\0\0");
    memory.put32(section + 8, 0x5000);
    memory.put32(section + 12, 0x1000);
    memory.put32(section + 16, 0x5000);
    memory.put32(section + 20, 0x400);
    // The export directory: names in order, each its own function.
    let mut sorted: Vec<&(&str, u32)> = exports.iter().collect();
    sorted.sort_by_key(|(name, _)| *name);
    let dir = base + 0x3000;
    memory.put32(dir + 20, sorted.len() as u32);
    memory.put32(dir + 24, sorted.len() as u32);
    memory.put32(dir + 28, 0x3100);
    memory.put32(dir + 32, 0x3180);
    memory.put32(dir + 36, 0x3200);
    let mut text = 0x3300u32;
    for (i, (name, rva)) in sorted.iter().enumerate() {
        memory.put32(base + 0x3100 + i as u64 * 4, *rva);
        memory.put32(base + 0x3180 + i as u64 * 4, text);
        memory.put(base + 0x3200 + i as u64 * 2, &(i as u16).to_le_bytes());
        memory.put(base + u64::from(text), name.as_bytes());
        memory.put(base + u64::from(text) + name.len() as u64, &[0]);
        text += name.len() as u32 + 1;
    }
}

pub const PROGRAM: u64 = 0x40_0000;
pub const KERNEL32: u64 = 0x7000_0000;
pub const PROGRAM_PATH: &str = "C:\\Program Files\\Probe\\dbg1613-x64.exe";

/// A process: the probe's program and KERNEL32 with one export.
pub fn process(wide: bool) -> (ApiContext, Memory) {
    let ctx = ApiContext::default();
    let mut memory = Memory::new(wide);
    image(&mut memory, PROGRAM, wide, EXPORTS, &[]);
    image(&mut memory, KERNEL32, wide, &[("GetTickCount", 0x1200), ("Sleep", 0x1220)], &[]);
    let mut ctx = ctx;
    ctx.image_base = PROGRAM as u32;
    ctx.modules.borrow_mut().push(LoadedModule { name: "dbg1613-x64.exe".into(), image_base: PROGRAM as u32, size: IMAGE_SIZE, ..Default::default() });
    ctx.modules.borrow_mut().push(LoadedModule { name: "KERNEL32.DLL".into(), image_base: KERNEL32 as u32, size: IMAGE_SIZE, ..Default::default() });
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.program_path = PROGRAM_PATH.as_bytes().to_vec();
        shared.pid = crate::win32::tid::next_id();
        shared.x64 = wide;
    }
    (ctx, memory)
}

/// GetCurrentProcess().
pub const ME: u64 = u64::MAX;

/// Call `name` as the program does; the last error after it.
pub fn call(ctx: &ApiContext, memory: &mut Memory, name: &str, args: &[u64]) -> (u64, u32) {
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let value = super::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} is DBGHELP's"));
    (value, ctx.shared.borrow().last_error)
}

/// A guest string at `va`.
pub fn text(memory: &mut Memory, va: u64, text: &str) -> u64 {
    memory.put(va, text.as_bytes());
    memory.put(va + text.len() as u64, &[0]);
    va
}
