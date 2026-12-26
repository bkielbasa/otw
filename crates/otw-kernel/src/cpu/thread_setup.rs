//! A thread's segments, TEB and TLS, and the CPUID a program sees.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The floating-point state a Windows thread starts with, whatever the
/// thread that makes it has (measured, #2385): the x87 control word
/// 0x027F with nothing raised and its registers empty, MXCSR 0x1F80. A
/// thread made on the CPU of the one that creates it starts as a copy of
/// that one's registers, so these are set for it.
pub(super) fn start_floating_point(uc: &mut Unicorn<'_, ()>) -> Result<(), uc_error> {
    uc.reg_write(Reg::FPSW, 0)?;
    uc.reg_write(Reg::FPTAG, 0xFFFF)?;
    uc.reg_write(Reg::MXCSR, 0x1F80)?;
    uc.reg_write(Reg::FPCW, 0x027F)
}

/// The FS descriptor: a data segment based at a TIB.
pub(super) fn fs_descriptor(base: u32) -> [u8; 8] {
    let limit = TIB_SIZE - 1;
    [
        limit as u8,
        (limit >> 8) as u8,
        base as u8,
        (base >> 8) as u8,
        (base >> 16) as u8,
        0x92, // present, DPL 0, data segment, read/write
        0x40, // 32-bit segment, byte granularity
        (base >> 24) as u8,
    ]
}

/// A 32-bit process's global descriptor table, with FS based at `tib`:
/// flat 32-bit code and data selectors, the TIB selector, and a selector
/// based at the synthetic Win95 state page for GS. Each CPU running a
/// thread of its own has its own copy (#395), as each Windows CPU has its
/// own GDT: FS is per thread, the table's memory is the process's.
pub(super) fn gdt32(tib: u32) -> [u8; 40] {
    let mut gdt = [0u8; 40];
    gdt[8..16].copy_from_slice(&[0xFF, 0xFF, 0, 0, 0, 0x9A, 0xCF, 0]);
    gdt[16..24].copy_from_slice(&[0xFF, 0xFF, 0, 0, 0, 0x92, 0xCF, 0]);
    gdt[24..32].copy_from_slice(&fs_descriptor(tib));
    let gs_base = WIN95_STATE_BASE;
    let gs_limit = WIN95_STATE_SIZE - 1;
    gdt[32..40].copy_from_slice(&[
        gs_limit as u8,
        (gs_limit >> 8) as u8,
        gs_base as u8,
        (gs_base >> 8) as u8,
        (gs_base >> 16) as u8,
        0x92,
        0xC0, // 32-bit segment, 4 KiB granularity
        (gs_base >> 24) as u8,
    ]);
    gdt
}

/// Point a 32-bit CPU at the GDT at `gdt` (`gdt32`) and load its
/// selectors (Unicorn ignores FS_BASE writes in 32-bit mode: the FS base
/// comes from the table).
pub(super) fn load_segments32(uc: &mut Unicorn<'_, ()>, gdt: u32) -> Result<(), uc_error> {
    let mut gdtr = [0u8; 24];
    gdtr[8..16].copy_from_slice(&(gdt as u64).to_le_bytes());
    gdtr[16..20].copy_from_slice(&39u32.to_le_bytes());
    uc.reg_write_long(Reg::GDTR, &gdtr)?;
    for (register, selector) in [
        (Reg::CS, CODE_SELECTOR),
        (Reg::DS, DATA_SELECTOR),
        (Reg::ES, DATA_SELECTOR),
        (Reg::SS, DATA_SELECTOR),
        (Reg::FS, FS_SELECTOR),
        (Reg::GS, DATA_SELECTOR),
    ] {
        uc.reg_write(register, selector as u64)?;
    }
    Ok(())
}

/// Point FS at another TIB.
pub(super) fn set_fs_base(uc: &mut Unicorn<'_, ()>, base: u32) -> Result<(), uc_error> {
    uc.mem_write((GDT_BASE + FS_SELECTOR) as u64, &fs_descriptor(base))?;
    uc.reg_write(Reg::FS, FS_SELECTOR as u64)
}

/// A 64-bit thread environment block at `teb`, made current through the GS
/// base: stack bounds, the self pointer, the client id and an (empty) PEB.
pub(super) fn init_teb64(uc: &mut Unicorn<'_, ()>, teb: u32, top: u32, bottom: u32, pid: u32, thread: u32) -> Result<(), RunError> {
    let peb = teb + 0x2000;
    for (offset, value) in [
        (0x00u32, u64::MAX),       // ExceptionList (unused on x64)
        (0x08, top as u64),        // StackBase
        (0x10, bottom as u64),     // StackLimit
        (crate::layout::TEB64_DEALLOCATION_STACK, bottom as u64),
        (0x30, teb as u64),        // Self
        (0x40, pid as u64),        // ClientId.UniqueProcess
        (0x48, thread as u64),     // ClientId.UniqueThread
        (0x60, peb as u64),        // ProcessEnvironmentBlock
        // PEB.ProcessParameters: an all-zero RTL_USER_PROCESS_PARAMETERS in
        // the PEB's unused tail (runtime libraries read its flags).
        (0x2000 + 0x20, (peb + 0x400) as u64),
    ] {
        uc.mem_write((teb + offset) as u64, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the TEB", error))?;
    }
    // PEB.LoaderLock: a critical section nobody holds (#1851).
    for (offset, value) in crate::layout::peb64_loader_lock(peb as u64) {
        uc.mem_write(peb as u64 + offset, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the PEB", error))?;
    }
    uc.reg_write(Reg::GS_BASE, teb as u64)
        .map_err(|error| RunError::Unicorn("setting the GS base", error))
}

/// The static TLS template of each module with a TLS directory, and its
/// index written to the module's index variable.
pub(super) fn tls_templates(process: &Image, uc: &mut Unicorn<'_, ()>) -> Vec<Vec<u8>> {
    let mut templates = Vec::new();
    for module in &process.modules {
        let memory = &module.memory;
        let read32 = |at: usize| memory.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let Some(pe) = read32(0x3C).map(|v| v as usize) else { continue };
        let x64 = module.image.is64;
        let directories = pe + 24 + if x64 { 112 } else { 96 };
        let (Some(rva), Some(size)) = (read32(directories + 9 * 8), read32(directories + 9 * 8 + 4)) else { continue };
        if rva == 0 || size == 0 {
            continue;
        }
        let at = rva as usize;
        // IMAGE_TLS_DIRECTORY: start, end, index address, callbacks (VAs,
        // pointer-sized), zero fill.
        let width = if x64 { 8 } else { 4 };
        let field = |index: usize| read32(at + index * width).unwrap_or(0);
        let (start, end, index_va) = (field(0), field(1), field(2));
        let zero_fill = read32(at + 4 * width).unwrap_or(0);
        let base = module.image.image_base;
        let data = memory.get(start.wrapping_sub(base) as usize..end.wrapping_sub(base) as usize).unwrap_or_default();
        // (SizeOfZeroFill is the file's: no template of gigabytes, #348.)
        let template = crate::sized::tls_template(data, zero_fill);
        let _ = uc.mem_write(index_va as u64, &(templates.len() as u32).to_le_bytes());
        templates.push(template);
    }
    templates
}

/// Give a thread its copies of the TLS templates: the TEB's
/// ThreadLocalStoragePointer (x64 TEB+0x58, x86 TIB+0x2C) points to an
/// array of one block per module.
pub(super) fn install_tls<'u, 'a>(uc: &mut Unicorn<'u, ()>, state: &Rc<RefCell<RunState<'a>>>, templates: &[Vec<u8>], teb: u32, x64: bool) -> Result<(), uc_error> {
    if templates.is_empty() {
        return Ok(());
    }
    let width = if x64 { 8 } else { 4 };
    let array_size = (templates.len() as u32 * width + 15) & !15;
    let total = array_size + templates.iter().map(|t| (t.len() as u32 + 15) & !15).sum::<u32>();
    let mut memory = UnicornGuestMemory { uc, run: Some(state) };
    let block = memory.map_region(0x1000_0000, total.max(1)).ok_or(uc_error::NOMEM)?;
    let mut cursor = block + array_size;
    for (index, template) in templates.iter().enumerate() {
        uc.mem_write(cursor as u64, template)?;
        uc.mem_write((block + index as u32 * width) as u64, &(cursor as u64).to_le_bytes()[..width as usize])?;
        cursor += (template.len() as u32 + 15) & !15;
    }
    let slot = if x64 { teb + 0x58 } else { teb + 0x2C };
    uc.mem_write(slot as u64, &(block as u64).to_le_bytes()[..width as usize])
}

/// CPUID as the emulated processor answers it, without SSE4.2. The
/// emulator's PCMPESTRI gets "equal ordered" searches wrong, and runtime
/// libraries (the C++ library's string search among them) use it only when
/// CPUID reports SSE4.2. Answers come from a scratch engine of the same
/// model, cached. `x64`: the engine runs 64-bit code (a 32-bit engine
/// ignores writes to RAX..RDX, so its answer goes to EAX..EDX, #172).
pub(super) fn hide_sse42(uc: &mut Unicorn<'_, ()>, x64: bool) -> Result<(), uc_error> {
    use std::{collections::HashMap, ffi::c_void};
    use unicorn_engine::RegisterX86;

    type Engine = *mut c_void;
    unsafe extern "C" {
        fn uc_hook_add(uc: Engine, hook: *mut usize, kind: i32, callback: *mut c_void, data: *mut c_void, begin: u64, end: u64, ...) -> i32;
        fn uc_reg_read(uc: Engine, reg: i32, value: *mut c_void) -> i32;
        fn uc_reg_write(uc: Engine, reg: i32, value: *const c_void) -> i32;
    }
    thread_local! {
        static ANSWERS: RefCell<HashMap<(u32, u32), [u32; 4]>> = RefCell::new(HashMap::new());
    }

    fn native(leaf: u32, subleaf: u32) -> [u32; 4] {
        let run = || -> Result<[u32; 4], uc_error> {
            let mut scratch = Unicorn::new(Arch::X86, Mode::MODE_64)?;
            scratch.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL)?;
            scratch.mem_write(0x1000, &[0x0F, 0xA2])?;
            scratch.reg_write(RegisterX86::RAX, leaf as u64)?;
            scratch.reg_write(RegisterX86::RCX, subleaf as u64)?;
            scratch.emu_start(0x1000, 0x1002, 0, 1)?;
            Ok([RegisterX86::RAX, RegisterX86::RBX, RegisterX86::RCX, RegisterX86::RDX]
                .map(|reg| scratch.reg_read(reg).unwrap_or(0) as u32))
        };
        run().unwrap_or([0; 4])
    }

    /// `data` is null for a 64-bit engine.
    extern "C" fn on_cpuid(uc: Engine, data: *mut c_void) -> i32 {
        let read = |reg: RegisterX86| {
            let mut value = 0u64;
            unsafe { uc_reg_read(uc, reg as i32, &mut value as *mut u64 as *mut c_void) };
            value as u32
        };
        let (leaf, subleaf) = (read(RegisterX86::EAX), read(RegisterX86::ECX));
        let mut answer = ANSWERS.with(|answers| *answers.borrow_mut().entry((leaf, subleaf)).or_insert_with(|| native(leaf, subleaf)));
        if leaf == 1 {
            answer[2] &= !(1 << 20); // SSE4.2
        }
        let registers = if data.is_null() {
            [RegisterX86::RAX, RegisterX86::RBX, RegisterX86::RCX, RegisterX86::RDX]
        } else {
            [RegisterX86::EAX, RegisterX86::EBX, RegisterX86::ECX, RegisterX86::EDX]
        };
        for (reg, value) in registers.into_iter().zip(answer) {
            let value = value as u64;
            unsafe { uc_reg_write(uc, reg as i32, &value as *const u64 as *const c_void) };
        }
        1 // the hook answered; skip the instruction
    }

    const UC_HOOK_INSN: i32 = 1 << 1;
    const UC_X86_INS_CPUID: i32 = 113;
    let mut hook = 0usize;
    let status = unsafe {
        uc_hook_add(uc.get_handle() as Engine, &mut hook, UC_HOOK_INSN, on_cpuid as *mut c_void, if x64 { std::ptr::null_mut() } else { 1 as *mut c_void }, 1, 0, UC_X86_INS_CPUID)
    };
    if status == 0 { Ok(()) } else { Err(uc_error::HOOK) }
}

/// The running thread's TIB.
pub(super) fn current_tib(state: &RunState<'_>) -> u32 {
    let id = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
    state.process.tib_of(id).unwrap_or(TIB_BASE)
}
