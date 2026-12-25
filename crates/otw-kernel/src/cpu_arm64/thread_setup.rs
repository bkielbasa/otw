//! Setting up an ARM64 thread: its 64-bit TEB, its TLS and its host stack.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn current_tib(state: &RunState<'_>) -> u32 {
    let id = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
    state.process.tib_of(id).unwrap_or(TIB_BASE)
}

pub(super) fn init_teb64(uc: &mut Unicorn<'_, ()>, teb: u32, top: u32, bottom: u32, pid: u32, thread: u32) -> Result<(), RunError> {
    let peb = teb + 0x2000;
    for (offset, value) in [
        (0x00u32, u64::MAX),
        (0x08, top as u64),
        (0x10, bottom as u64),
        (crate::layout::TEB64_DEALLOCATION_STACK, bottom as u64),
        (0x30, teb as u64),
        (0x40, pid as u64),
        (0x48, thread as u64),
        (0x60, peb as u64),
        (0x2000 + 0x20, (peb + 0x400) as u64),
    ] {
        uc.mem_write((teb + offset) as u64, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the ARM64 TEB", error))?;
    }
    // PEB.LoaderLock: a critical section nobody holds (#1851).
    for (offset, value) in crate::layout::peb64_loader_lock(peb as u64) {
        uc.mem_write(peb as u64 + offset, &value.to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the ARM64 PEB", error))?;
    }
    uc.reg_write(Reg::X18, teb as u64)
        .map_err(|error| RunError::Unicorn("setting X18 to the TEB", error))
}

pub(super) fn tls_templates(process: &Image, uc: &mut Unicorn<'_, ()>) -> Vec<Vec<u8>> {
    let mut templates = Vec::new();
    for module in &process.modules {
        let memory = &module.memory;
        let read32 = |at: usize| memory.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let Some(pe) = read32(0x3C).map(|v| v as usize) else { continue };
        let directories = pe + 24 + 112;
        let (Some(rva), Some(size)) = (read32(directories + 9 * 8), read32(directories + 9 * 8 + 4)) else { continue };
        if rva == 0 || size == 0 {
            continue;
        }
        let at = rva as usize;
        let field = |index: usize| read32(at + index * 8).unwrap_or(0);
        let (start, end, index_va) = (field(0), field(1), field(2));
        let zero_fill = read32(at + 32).unwrap_or(0);
        let base = module.image.image_base;
        let data = memory.get(start.wrapping_sub(base) as usize..end.wrapping_sub(base) as usize).unwrap_or_default();
        // (SizeOfZeroFill is the file's: no template of gigabytes, #348.)
        let template = crate::sized::tls_template(data, zero_fill);
        let _ = uc.mem_write(index_va as u64, &(templates.len() as u32).to_le_bytes());
        templates.push(template);
    }
    templates
}

pub(super) fn install_tls<'u, 'a>(
    uc: &mut Unicorn<'u, ()>,
    state: &Rc<RefCell<RunState<'a>>>,
    templates: &[Vec<u8>],
    teb: u32,
) -> Result<(), uc_error> {
    if templates.is_empty() {
        return Ok(());
    }
    let array_size = (templates.len() as u32 * 8 + 15) & !15;
    let total = array_size + templates.iter().map(|t| (t.len() as u32 + 15) & !15).sum::<u32>();
    let mut memory = Arm64GuestMemory { uc, run: Some(state) };
    let block = memory.map_region(0x1000_0000, total.max(1)).ok_or(uc_error::NOMEM)?;
    let mut cursor = block + array_size;
    for (index, template) in templates.iter().enumerate() {
        uc.mem_write(cursor as u64, template)?;
        uc.mem_write((block + index as u32 * 8) as u64, &(cursor as u64).to_le_bytes())?;
        cursor += (template.len() as u32 + 15) & !15;
    }
    uc.mem_write((teb + 0x58) as u64, &(block as u64).to_le_bytes())
}

/// A host stack for a thread of the process `run` (#489): on it the
/// thread's code runs from where it is told to go on (`StrandLink::begin`)
/// until it comes off the CPU at its top level (it parks, and is told
/// where to go on when it is next run) or ends (the stack ends).
pub(super) fn thread_stack(uc: &Unicorn<'_, ()>, run: &Rc<RefCell<RunState<'_>>>) -> Option<Box<HostStack>> {
    let link = Rc::new(StrandLink::default());
    let engine = uc.get_handle() as usize;
    let body = {
        let link = link.clone();
        // SAFETY: only the lifetime changes. The run state (and the
        // engine) outlive every host stack: `drain_strands` ends them
        // before the process goes, and one it cannot end is leaked with
        // this reference, which then keeps the state for good.
        let run: Rc<RefCell<RunState<'static>>> = unsafe { std::mem::transmute(run.clone()) };
        move |me: super::strand::Handle| {
            // SAFETY: the process's engine, open while its threads run; a
            // wrapper made so does not close it.
            let Ok(mut uc) = (unsafe { Unicorn::from_handle(engine as *mut _) }) else {
                link.result.set(Some(Err(uc_error::HANDLE)));
                return;
            };
            while !link.die.get() {
                let result = emulate(&mut uc, &run, link.begin.get(), THREAD_STOP, 0, 0);
                link.result.set(Some(result));
                let again = {
                    let state = run.borrow();
                    matches!(state.thread_signal, Some(ThreadSignal::Suspend)) && state.exit_code.is_none() && state.error.is_none()
                };
                if !again {
                    break;
                }
                me.park();
            }
        }
    };
    // SAFETY: see `run` above.
    unsafe { HostStack::new(link, Box::new(body)) }
}
