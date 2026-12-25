//! What the .NET runtime (`coreclr.dll`) asks of KERNEL32, ADVAPI32 and
//! OLE32 beyond the rest of NT 6: processor groups and ideal processors,
//! NUMA allocation, the extended (XSTATE) thread context, fail-fast exits,
//! function tables it gives through a callback (its JIT-compiled code),
//! event tracing and the COM hooks it installs.
//!
//! OTW's machine is the one `GetSystemInfo` describes: one processor in
//! group 0 and NUMA node 0, no AVX state saved in thread contexts (so the
//! runtime asks for plain contexts).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, win32};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// The x64 CONTEXT: its size and where ContextFlags is.
pub const CONTEXT_SIZE: u32 = 0x4D0;
const CONTEXT_FLAGS: u32 = 0x30;
/// XSTATE_MASK_LEGACY (x87 and SSE): no AVX.
const XSTATE_LEGACY: u64 = 3;

const S_OK: u64 = 0;
const RPC_S_CALLPENDING: u64 = 0x8001_0115;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetEnabledXStateFeatures" | "RoUninitialize" => 0,
        // (A ULARGE_INTEGER cookie, a DWORD64 mask: two 32-bit slots each,
        // one 64-bit one, `x64::wide_values`, #2127.)
        "CoRevokeInitializeSpy" => 2,
        "SetXStateFeaturesMask" => 3,
        "GetThreadGroupAffinity" | "GetThreadIdealProcessorEx" | "GetNumaProcessorNodeEx" | "SetThreadErrorMode"
        | "CoRegisterInitializeSpy"
        | "QueryThreadCycleTime" | "QueryProcessCycleTime" | "VirtualUnlock" => 2,
        "GetProcessGroupAffinity" | "SetThreadGroupAffinity" | "SetThreadIdealProcessorEx" | "LocateXStateFeature"
        | "CopyContext" | "RaiseFailFastException" => 3,
        "InitializeContext" | "SignalObjectAndWait" | "EventWrite" => 4,
        "CoWaitForMultipleHandles" => 5,
        "VirtualAllocExNuma" | "RtlInstallFunctionTableCallback" => 6,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // ── Processor groups: one group, with the processors the program's
        // threads run on ──
        // (Every out whole: CoreCLR's are on its heaps and stacks, which
        // a 64-bit process may have above 4 GiB, #2007.)
        "GetProcessGroupAffinity" => {
            // (process, &count in/out, groups)
            let room = memory.read_u16_at(a[1]).unwrap_or(0);
            let _ = memory.write_bytes_at(a[1], &1u16.to_le_bytes());
            if room < 1 {
                return Some(fail(ctx, 122)); // ERROR_INSUFFICIENT_BUFFER
            }
            let _ = memory.write_bytes_at(a[2], &0u16.to_le_bytes());
            1
        }
        "GetThreadGroupAffinity" => {
            // GROUP_AFFINITY: mask, group, reserved.
            write_group_affinity(ctx, memory, a[1]);
            1
        }
        "SetThreadGroupAffinity" => {
            // (thread, new, &previous)
            if a[2] != 0 {
                write_group_affinity(ctx, memory, a[2]);
            }
            1
        }
        "GetThreadIdealProcessorEx" => {
            // PROCESSOR_NUMBER: group 0, number 0.
            let _ = memory.write_u32_at(a[1], 0);
            1
        }
        "SetThreadIdealProcessorEx" => {
            if a[2] != 0 {
                let _ = memory.write_u32_at(a[2], 0);
            }
            1
        }
        "GetNumaProcessorNodeEx" => {
            // (&processor number, &node)
            let _ = memory.write_bytes_at(a[1], &0u16.to_le_bytes());
            1
        }
        "VirtualAllocExNuma" => {
            // (process, address, size, type, protect, node): this process's
            // memory, node 0 being all there is.
            return crate::win32::nt::call(ctx, memory, "VirtualAlloc", &a[1..5]).and_then(|o| o.wide);
        }
        "VirtualUnlock" => 1,
        "QueryThreadCycleTime" | "QueryProcessCycleTime" => {
            // (thread or process, &cycles): the time since start-up in
            // nanoseconds stands in for the CPU's cycles (the JIT times
            // its phases with them).
            let cycles = ctx.shared.borrow().started.elapsed().as_nanos() as u64;
            let _ = memory.write_u64_at(a[1], cycles);
            1
        }
        // Kept for the thread, for GetThreadErrorMode (#1941).
        "SetThreadErrorMode" => {
            let thread = memory.current_thread();
            u64::from(crate::win32::smallapi::set_thread_error_mode(ctx, memory, thread, p(0), a[1]))
        }
        // ── Thread contexts: no extended state ──
        "GetEnabledXStateFeatures" => XSTATE_LEGACY,
        "SetXStateFeaturesMask" => 1,
        "LocateXStateFeature" => {
            if a[2] != 0 {
                let _ = memory.write_u32_at(a[2], 0);
            }
            0
        }
        "InitializeContext" => {
            // (buffer, flags, &context, &length): a CONTEXT aligned to 16
            // bytes in the buffer; asked with no buffer, the length needed.
            // After it the CONTEXT_EX Windows lays out, with CONTEXT_XSTATE
            // the XSAVE area of the legacy state (#1105). Each pointer
            // whole: a 64-bit program's buffer may be above 4 GiB (#1963).
            let x64 = memory.ptr_size() == 8;
            let (size, flags_at) = if x64 { (CONTEXT_SIZE, CONTEXT_FLAGS) } else { (0x2CC, 0) };
            let needed = super::thread_ctx::init_length(p(1), x64);
            let room = memory.read_u32_at(a[3]).unwrap_or(0);
            let _ = memory.write_u32_at(a[3], needed);
            if a[0] == 0 || room < needed {
                return Some(fail(ctx, 122));
            }
            let context = (a[0] + 15) & !15;
            let _ = memory.write_bytes_at(context, &vec![0u8; size as usize]);
            let _ = memory.write_u32_at(context + u64::from(flags_at), p(1));
            // (Its offsets are relative: the low half aligns as the whole.)
            let ex = super::thread_ctx::init_context_ex(context as u32, p(1), x64);
            let end = context + u64::from(size);
            let _ = memory.write_bytes_at(end, &ex);
            if p(1) & super::thread_ctx::CONTEXT_XSTATE != 0 {
                let offset = i32::from_le_bytes(ex[16..20].try_into().unwrap_or([0; 4]));
                let _ = memory.write_bytes_at(end.wrapping_add_signed(i64::from(offset)), &[0u8; 64]);
            }
            let _ = memory.write_ptr_at(a[2], context);
            1
        }
        "CopyContext" => {
            // (destination, flags, source), both whole (#1963)
            let bytes = memory.read_bytes_at(a[2], CONTEXT_SIZE as usize).unwrap_or_default();
            let flags = memory.read_u32_at(a[0] + u64::from(CONTEXT_FLAGS)).unwrap_or(p(1));
            let _ = memory.write_bytes_at(a[0], &bytes);
            let _ = memory.write_u32_at(a[0] + u64::from(CONTEXT_FLAGS), flags);
            1
        }
        // ── Function tables the program looks up itself ──
        "RtlInstallFunctionTableCallback" => {
            // (identifier, base, length, callback, context, out-of-process
            // DLL): the identifier's two low bits must be set.
            if a[0] & 3 != 3 {
                return Some(0);
            }
            let mut shared = ctx.shared.borrow_mut();
            shared.nt6.table_callbacks.push(TableCallback { id: a[0], base: a[1], length: a[2], callback: a[3], context: a[4] });
            1
        }
        // ── Signals and waits ──
        "SignalObjectAndWait" => {
            // (signal, wait, timeout, alertable): set the event, release
            // the mutex or semaphore, then wait.
            let kind = crate::win32::sync::object_kind(ctx, p(0));
            let signalled = match kind {
                Some(ObjectKind::Event) => win32(ctx, memory, "KERNEL32.dll", "SetEvent", &[p(0)]),
                Some(ObjectKind::Mutex) => win32(ctx, memory, "KERNEL32.dll", "ReleaseMutex", &[p(0)]),
                Some(ObjectKind::Semaphore) => win32(ctx, memory, "KERNEL32.dll", "ReleaseSemaphore", &[p(0), 1, 0]), // guard: values (a handle)
                _ => 0,
            };
            if signalled == 0 {
                return Some(fail(ctx, 6) | u32::MAX as u64); // WAIT_FAILED
            }
            win32(ctx, memory, "KERNEL32.dll", "WaitForSingleObjectEx", &[p(1), p(2), p(3)]) as u64
        }
        // The Windows Runtime needs no tidying up.
        "RoUninitialize" => 0,
        // (SetThreadToken, RevertToSelf and SetKernelObjectSecurity are
        // `security::api`'s: threads impersonate.)
        // ── Event tracing: no sessions listen ──
        "EventWrite" => 0,
        // ── COM hooks ──
        // (CoGetContextToken and CoGetObjectContext are `objctx`'s.)
        "CoRegisterInitializeSpy" => {
            // The spy is kept but never told: (spy, &cookie).
            let _ = memory.write_u64_at(a[1], 1);
            S_OK
        }
        "CoRevokeInitializeSpy" => S_OK,
        "CoWaitForMultipleHandles" => {
            // (flags, timeout, count, handles, &index): COWAIT_WAITALL 1,
            // COWAIT_ALERTABLE 2.
            let flags = p(0);
            // A single-threaded apartment's objects called from another
            // meanwhile run as it waits (#1622).
            if crate::win32::nt6::apartment::window_of(ctx, memory.current_thread()).is_some() {
                return Some(crate::win32::nt6::apartment::co_wait(ctx, memory, flags, p(1), p(2), a[3], a[4]));
            }
            // (No handles: a wait for the time alone, as before
            // WaitForMultipleObjects refused a count of 0, #1373.)
            let result = if p(2) == 0 {
                match win32(ctx, memory, "KERNEL32.dll", "SleepEx", &[p(1), u32::from(flags & 2 != 0)]) {
                    0 => 0x102,
                    other => other,
                }
            } else {
                // (The handles' array whole, #2019.)
                crate::win32::nt6::apartment::wait_for_multiple(ctx, memory, p(2), a[3], flags & 1, p(1), u32::from(flags & 2 != 0))
            };
            match result {
                0x102 => RPC_S_CALLPENDING,
                u32::MAX => 0x8007_0006,
                index => {
                    let _ = memory.write_u32_at(a[4], index);
                    S_OK
                }
            }
        }
        _ => return None,
    })
}

/// RaiseFailFastException(record, context, flags): the process ends at
/// once with the record's code (STATUS_FAIL_FAST_EXCEPTION without one).
pub fn fail_fast(memory: &mut dyn GuestMemory, record: u64) -> crate::win32::ApiOutcome {
    const STATUS_FAIL_FAST_EXCEPTION: u32 = 0xC000_0602;
    let code = if record != 0 { memory.read_u32_at(record).unwrap_or(STATUS_FAIL_FAST_EXCEPTION) } else { STATUS_FAIL_FAST_EXCEPTION };
    eprintln!("[clr] RaiseFailFastException {code:#x}");
    crate::win32::ApiOutcome { value: code, wide: Some(code as u64), arg_count: 3, exit_code: Some(code) }
}

/// GROUP_AFFINITY: every processor of group 0 the program's threads run
/// on (#468), the group (0), reserved words.
fn write_group_affinity(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) {
    let mut bytes = vec![0u8; 16];
    let mask = crate::win32::processor_mask(crate::win32::processor_count(ctx, memory.ptr_size() == 8));
    if memory.ptr_size() == 8 {
        bytes[..8].copy_from_slice(&mask.to_le_bytes());
    } else {
        bytes[..4].copy_from_slice(&(mask as u32).to_le_bytes());
    }
    let _ = memory.write_bytes_at(va, &bytes);
}

use crate::win32::sync::ObjectKind;

/// A function table a program installed with a callback: code in
/// [base, base + length) is looked up by calling `callback(pc, context)`.
#[derive(Clone, Copy, Debug)]
pub struct TableCallback {
    pub id: u64,
    pub base: u64,
    pub length: u64,
    pub callback: u64,
    pub context: u64,
}

/// The callback table covering `pc`, if any.
pub fn table_callback(ctx: &ApiContext, pc: u64) -> Option<TableCallback> {
    ctx.shared.borrow().nt6.table_callbacks.iter().copied().find(|t| pc >= t.base && pc - t.base < t.length)
}

/// RtlDeleteFunctionTable of a table installed with a callback.
pub fn delete_table_callback(ctx: &ApiContext, id: u64) -> bool {
    let tables = &mut ctx.shared.borrow_mut().nt6.table_callbacks;
    let before = tables.len();
    tables.retain(|t| t.id != id);
    tables.len() != before
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::super::testing::{call, last_error, x64};
    use super::*;

    #[test]
    fn one_processor_group_holds_the_one_processor() {
        let (ctx, mut m) = x64();
        // Asked with no room: the count needed.
        let _ = m.write_bytes(0x100, &0u16.to_le_bytes());
        assert_eq!(call(&ctx, &mut m, "GetProcessGroupAffinity", &[u64::MAX, 0x100, 0x200]), 0);
        assert_eq!(last_error(&ctx), 122);
        assert_eq!(m.read_bytes(0x100, 2).unwrap(), [1, 0]);
        let _ = m.write_bytes(0x200, &[7, 7]);
        assert_eq!(call(&ctx, &mut m, "GetProcessGroupAffinity", &[u64::MAX, 0x100, 0x200]), 1);
        assert_eq!(m.read_bytes(0x200, 2).unwrap(), [0, 0], "group 0");
        let _ = m.write_bytes(0x300, &[0xFF; 16]);
        assert_eq!(call(&ctx, &mut m, "GetThreadGroupAffinity", &[u64::MAX - 1, 0x300]), 1);
        assert_eq!(m.read_u64(0x300), Some(1), "processor 0 only");
        assert_eq!(m.read_bytes(0x308, 2).unwrap(), [0, 0]);
    }

    #[test]
    fn contexts_are_plain_and_aligned() {
        // CoreCLR sizes a context buffer, then places the context in it.
        let (ctx, mut m) = x64();
        assert_eq!(call(&ctx, &mut m, "GetEnabledXStateFeatures", &[]), 3, "no AVX state");
        let _ = m.write_u32(0x100, 0);
        assert_eq!(call(&ctx, &mut m, "InitializeContext", &[0, 0x10_000B, 0x108, 0x100]), 0);
        let needed = m.read_u32(0x100).unwrap();
        assert!(needed >= CONTEXT_SIZE);
        assert_eq!(call(&ctx, &mut m, "InitializeContext", &[0x1004, 0x10_000B, 0x108, 0x100]), 1);
        let context = m.read_u64(0x108).unwrap() as u32;
        assert_eq!(context, 0x1010, "aligned to 16");
        assert_eq!(m.read_u32(context + CONTEXT_FLAGS), Some(0x10_000B));
        // CopyContext keeps the destination's flags.
        let _ = m.write_u32(0x3000 + 0xF8, 0x1234); // Rip
        assert_eq!(call(&ctx, &mut m, "CopyContext", &[context as u64, 0x10_000B, 0x3000]), 1);
        assert_eq!(m.read_u32(context + 0xF8), Some(0x1234));
        assert_eq!(m.read_u32(context + CONTEXT_FLAGS), Some(0x10_000B));
    }

    #[test]
    fn the_runtimes_smaller_questions() {
        let (ctx, mut m) = x64();
        // The JIT's timing, the runtime's shutdown and thread modes.
        assert_eq!(call(&ctx, &mut m, "QueryThreadCycleTime", &[u64::MAX - 1, 0x200]), 1);
        assert_eq!(call(&ctx, &mut m, "RoUninitialize", &[]), 0);
        let _ = m.write_u32(0x300, 7);
        assert_eq!(call(&ctx, &mut m, "SetThreadErrorMode", &[1, 0x300]), 1);
        assert_eq!(m.read_u32(0x300), Some(0));
        // Fail-fast ends the process with the record's code.
        let _ = m.write_u32(0x400, 0xC000_0409);
        assert_eq!(fail_fast(&mut m, 0x400).exit_code, Some(0xC000_0409));
        assert_eq!(fail_fast(&mut m, 0).exit_code, Some(0xC000_0602));
    }

    #[test]
    fn a_callback_table_covers_its_range_until_deleted() {
        let (ctx, mut m) = x64();
        // The identifier must have its two low bits set.
        assert_eq!(call(&ctx, &mut m, "RtlInstallFunctionTableCallback", &[0x5000, 0x10_0000, 0x1000, 0x7000, 0x42, 0]), 0);
        assert_eq!(call(&ctx, &mut m, "RtlInstallFunctionTableCallback", &[0x5003, 0x10_0000, 0x1000, 0x7000, 0x42, 0]), 1);
        let table = table_callback(&ctx, 0x10_0800).expect("covered");
        assert_eq!((table.callback, table.context), (0x7000, 0x42));
        assert!(table_callback(&ctx, 0x10_1000).is_none());
        assert!(delete_table_callback(&ctx, 0x5003));
        assert!(table_callback(&ctx, 0x10_0800).is_none());
    }
}
