//! Windows Error Reporting's functions (#487): what a program registers
//! for its crash report (KERNEL32's `WerRegisterMemoryBlock`,
//! `WerRegisterFile`, `WerSetFlags`...), the reports it makes itself
//! (wer.dll's `WerReportCreate`/`AddDump`/`Submit`) and the programs left
//! out of reporting (`WerAddExcludedApplication`).
//!
//! Registered memory blocks go into the crash dump OTW writes (see
//! `minidump::crash_dump`); WER_FAULT_REPORTING_NO_UI takes the crash
//! dialog away; an excluded program's crash has no report and no dump.
//! A report a program submits itself is answered as Windows answers with
//! reporting off: S_OK and WerDisabled. Nothing is sent anywhere.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::own_process;
use crate::win32::{werfault::WER_KEY, ApiContext, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_HANDLE: u64 = 0x8007_0006;
/// HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER): past WER_MAX_REGISTERED_ENTRIES.
const E_FULL: u64 = 0x8007_007A;
/// WER_E_NOT_FOUND (HRESULT_FROM_WIN32(ERROR_NOT_FOUND)).
const E_NOT_FOUND: u64 = 0x8007_0490;

/// WER_MAX_MEMORY_BLOCK_SIZE, WER_MAX_REGISTERED_ENTRIES.
pub const MAX_BLOCK: u32 = 64 * 1024;
const MAX_ENTRIES: usize = 512;
/// The flags WerSetFlags knows (NOHEAP, QUEUE, DISABLE_THREAD_SUSPENSION,
/// QUEUE_UPLOAD, ALWAYS_SHOW_UI, NO_UI...).
const FLAGS: u32 = 0x3F;
/// WER_SUBMIT_RESULT's WerDisabled.
pub const WER_DISABLED: u32 = 5;

/// A report a program made (WerReportCreate).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub event: String,
    pub kind: u32,
    pub parameters: BTreeMap<u32, (String, String)>,
    /// WerReportAddDump's dump type, when one was added.
    pub dump: Option<u32>,
    pub files: Vec<String>,
}

/// A process's WER registrations.
#[derive(Debug, Default)]
pub struct State {
    /// WerSetFlags.
    pub flags: u32,
    /// WerRegisterMemoryBlock: address and size.
    pub blocks: Vec<(u64, u32)>,
    /// WerRegisterExcludedMemoryBlock.
    pub excluded_blocks: Vec<(u64, u32)>,
    /// WerRegisterFile: path, type, flags.
    pub files: Vec<(String, u32, u32)>,
    /// WerRegisterCustomMetadata.
    pub metadata: BTreeMap<String, String>,
    /// Open reports by handle.
    pub reports: BTreeMap<u32, Report>,
    pub next_report: u32,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WerUnregisterAppLocalDump" => 0,
        "WerUnregisterMemoryBlock" | "WerUnregisterExcludedMemoryBlock" | "WerSetFlags" | "WerUnregisterFile"
        | "WerUnregisterCustomMetadata" | "WerReportCloseHandle" | "WerRegisterAppLocalDump" => 1,
        "WerRegisterMemoryBlock" | "WerRegisterExcludedMemoryBlock" | "WerGetFlags" | "WerRegisterCustomMetadata"
        | "WerAddExcludedApplication" | "WerRemoveExcludedApplication" => 2,
        "WerRegisterFile" | "WerReportSetUIOption" => 3,
        "WerReportCreate" | "WerReportSetParameter" | "WerReportAddFile" | "WerReportSubmit" => 4,
        "WerReportAddDump" => 7,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let mut a = a.to_vec();
    a.resize(8, 0);
    // A string whole: a 64-bit program's above 4 GiB was none, and its
    // call E_INVALIDARG (#2028).
    let text = |memory: &mut dyn GuestMemory, at: u64| -> Option<String> {
        (at != 0).then(|| String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, at)))
    };
    let mut shared = ctx.shared.borrow_mut();
    let wer = &mut shared.nt6.wer;
    Some(match name {
        // (address, size): into the crash dump, 64 KiB each, 512 at most.
        "WerRegisterMemoryBlock" | "WerRegisterExcludedMemoryBlock" => {
            let size = a[1] as u32;
            let list = if name == "WerRegisterMemoryBlock" { &mut wer.blocks } else { &mut wer.excluded_blocks };
            if a[0] == 0 || size == 0 || (size > MAX_BLOCK && name == "WerRegisterMemoryBlock") {
                E_INVALIDARG
            } else if list.len() >= MAX_ENTRIES {
                E_FULL
            } else {
                list.retain(|b| b.0 != a[0]);
                list.push((a[0], size));
                S_OK
            }
        }
        "WerUnregisterMemoryBlock" | "WerUnregisterExcludedMemoryBlock" => {
            let list = if name == "WerUnregisterMemoryBlock" { &mut wer.blocks } else { &mut wer.excluded_blocks };
            let before = list.len();
            list.retain(|b| b.0 != a[0]);
            if list.len() == before { E_NOT_FOUND } else { S_OK }
        }
        "WerSetFlags" => {
            if a[0] as u32 & !FLAGS != 0 {
                E_INVALIDARG
            } else {
                wer.flags = a[0] as u32;
                S_OK
            }
        }
        // (process, &flags): this process's.
        "WerGetFlags" => {
            let flags = wer.flags;
            drop(shared);
            if a[1] == 0 || own_process(ctx, a[0]) != Some(true) {
                return Some(E_INVALIDARG);
            }
            let _ = memory.write_u32_at(a[1], flags);
            S_OK
        }
        // (path, type, flags)
        "WerRegisterFile" => {
            drop(shared);
            let Some(path) = text(memory, a[0]) else { return Some(E_INVALIDARG) };
            let wer = &mut ctx.shared.borrow_mut().nt6.wer;
            if wer.files.len() >= MAX_ENTRIES {
                return Some(E_FULL);
            }
            wer.files.retain(|f| !f.0.eq_ignore_ascii_case(&path));
            wer.files.push((path, a[1] as u32, a[2] as u32));
            S_OK
        }
        "WerUnregisterFile" => {
            drop(shared);
            let Some(path) = text(memory, a[0]) else { return Some(E_INVALIDARG) };
            let wer = &mut ctx.shared.borrow_mut().nt6.wer;
            let before = wer.files.len();
            wer.files.retain(|f| !f.0.eq_ignore_ascii_case(&path));
            if wer.files.len() == before { E_NOT_FOUND } else { S_OK }
        }
        "WerRegisterCustomMetadata" | "WerUnregisterCustomMetadata" => {
            drop(shared);
            let Some(key) = text(memory, a[0]) else { return Some(E_INVALIDARG) };
            let value = text(memory, a[1]);
            let wer = &mut ctx.shared.borrow_mut().nt6.wer;
            if name == "WerUnregisterCustomMetadata" {
                return Some(if wer.metadata.remove(&key).is_some() { S_OK } else { E_NOT_FOUND });
            }
            wer.metadata.insert(key, value.unwrap_or_default());
            S_OK
        }
        // Packaged applications' own dump folder: this is not one.
        "WerRegisterAppLocalDump" | "WerUnregisterAppLocalDump" => 0x8007_3D54, // HRESULT_FROM_WIN32(APPMODEL_ERROR_NO_PACKAGE)
        // (event type, report type, &information, &handle)
        "WerReportCreate" => {
            drop(shared);
            let Some(event) = text(memory, a[0]) else { return Some(E_INVALIDARG) };
            // WER_REPORT_TYPE: non-critical .. kernel.
            if a[3] == 0 || a[1] > 4 || event.is_empty() {
                return Some(E_INVALIDARG);
            }
            let wer = &mut ctx.shared.borrow_mut().nt6.wer;
            wer.next_report += 1;
            let handle = 0x5745_0000 | (wer.next_report & 0xFFFF);
            wer.reports.insert(handle, Report { event, kind: a[1] as u32, ..Report::default() });
            let _ = memory.write_ptr_at(a[3], u64::from(handle));
            S_OK
        }
        "WerReportCloseHandle" => {
            if wer.reports.remove(&(a[0] as u32)).is_some() { S_OK } else { E_INVALIDARG }
        }
        // (report, index, name, value): ten parameters.
        "WerReportSetParameter" => {
            if !wer.reports.contains_key(&(a[0] as u32)) {
                return Some(E_HANDLE);
            }
            drop(shared);
            let (Some(value), true) = (text(memory, a[3]), a[1] < 10) else { return Some(E_INVALIDARG) };
            let label = text(memory, a[2]).unwrap_or_default();
            if let Some(report) = ctx.shared.borrow_mut().nt6.wer.reports.get_mut(&(a[0] as u32)) {
                report.parameters.insert(a[1] as u32, (label, value));
            }
            S_OK
        }
        // (report, process, thread, dump type, &exception, &options, flags)
        "WerReportAddDump" => {
            // WER_DUMP_TYPE: micro, mini, heap, triage.
            if !(1..=4).contains(&a[3]) || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            match wer.reports.get_mut(&(a[0] as u32)) {
                Some(report) => {
                    report.dump = Some(a[3] as u32);
                    S_OK
                }
                None => E_HANDLE,
            }
        }
        // (report, path, file type, flags)
        "WerReportAddFile" => {
            if !wer.reports.contains_key(&(a[0] as u32)) {
                return Some(E_HANDLE);
            }
            drop(shared);
            let Some(path) = text(memory, a[1]) else { return Some(E_INVALIDARG) };
            if let Some(report) = ctx.shared.borrow_mut().nt6.wer.reports.get_mut(&(a[0] as u32)) {
                report.files.push(path);
            }
            S_OK
        }
        "WerReportSetUIOption" => {
            if wer.reports.contains_key(&(a[0] as u32)) { S_OK } else { E_HANDLE }
        }
        // (report, consent, flags, &result): reporting is off.
        "WerReportSubmit" => {
            if !wer.reports.contains_key(&(a[0] as u32)) {
                return Some(E_HANDLE);
            }
            drop(shared);
            if a[3] != 0 {
                let _ = memory.write_u32_at(a[3], WER_DISABLED);
            }
            S_OK
        }
        // (program, all users): its crashes are not reported.
        "WerAddExcludedApplication" | "WerRemoveExcludedApplication" => {
            drop(shared);
            let Some(program) = text(memory, a[0]).filter(|p| !p.is_empty()) else { return Some(E_INVALIDARG) };
            let program = program.rsplit(['\\', '/']).next().unwrap_or(&program).to_string();
            let root = if a[1] as u32 != 0 { "HKEY_LOCAL_MACHINE" } else { "HKEY_CURRENT_USER" };
            let key = format!("{root}\\{WER_KEY}\\ExcludedApplications");
            if name == "WerAddExcludedApplication" {
                crate::win32::registry::set(&key, &program, 4, &1u32.to_le_bytes());
            } else {
                if crate::win32::registry::query(&key, &program).is_none() {
                    return Some(E_NOT_FOUND);
                }
                crate::win32::registry::delete_value(&key, &program);
            }
            S_OK
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn wide(memory: &mut dyn GuestMemory, at: u32, text: &str) -> u64 {
        let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes.extend_from_slice(&[0, 0]);
        let _ = memory.write_bytes(at, &bytes);
        at as u64
    }

    #[test]
    fn memory_blocks_flags_files_and_metadata_are_kept_for_the_crash_report() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let m = &mut memory;
        assert_eq!(call(&ctx, m, "WerRegisterMemoryBlock", &[0x5000, 0x100]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerRegisterMemoryBlock", &[0x9000, MAX_BLOCK as u64 + 1]), Some(E_INVALIDARG));
        assert_eq!(call(&ctx, m, "WerRegisterMemoryBlock", &[0, 0x10]), Some(E_INVALIDARG));
        assert_eq!(call(&ctx, m, "WerRegisterMemoryBlock", &[0x5000, 0x200]), Some(S_OK), "the same address again: its new size");
        assert_eq!(ctx.shared.borrow().nt6.wer.blocks, [(0x5000, 0x200)]);
        assert_eq!(call(&ctx, m, "WerUnregisterMemoryBlock", &[0x5000]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerUnregisterMemoryBlock", &[0x5000]), Some(E_NOT_FOUND));
        for index in 0..MAX_ENTRIES as u64 {
            assert_eq!(call(&ctx, m, "WerRegisterMemoryBlock", &[0x10_0000 + index * 0x10, 8]), Some(S_OK));
        }
        assert_eq!(call(&ctx, m, "WerRegisterMemoryBlock", &[0x90_0000, 8]), Some(E_FULL));

        assert_eq!(call(&ctx, m, "WerSetFlags", &[0x20]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerSetFlags", &[0x100]), Some(E_INVALIDARG));
        assert_eq!(call(&ctx, m, "WerGetFlags", &[u32::MAX as u64, 0x6000]), Some(S_OK));
        assert_eq!(m.read_u32(0x6000), Some(0x20));
        assert_eq!(call(&ctx, m, "WerGetFlags", &[u32::MAX as u64, 0]), Some(E_INVALIDARG));

        let path = wide(m, 0x7000, "C:\\Users\\Alice\\log.txt");
        assert_eq!(call(&ctx, m, "WerRegisterFile", &[path, 4, 0]), Some(S_OK));
        assert_eq!(ctx.shared.borrow().nt6.wer.files, [("C:\\Users\\Alice\\log.txt".to_string(), 4, 0)]);
        assert_eq!(call(&ctx, m, "WerUnregisterFile", &[path]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerUnregisterFile", &[path]), Some(E_NOT_FOUND));

        let (key, value) = (wide(m, 0x7100, "Channel"), wide(m, 0x7200, "release"));
        assert_eq!(call(&ctx, m, "WerRegisterCustomMetadata", &[key, value]), Some(S_OK));
        assert_eq!(ctx.shared.borrow().nt6.wer.metadata.get("Channel").map(String::as_str), Some("release"));
        assert_eq!(call(&ctx, m, "WerUnregisterCustomMetadata", &[key]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerUnregisterCustomMetadata", &[key]), Some(E_NOT_FOUND));
    }

    #[test]
    fn a_report_is_made_filled_and_submitted_to_reporting_that_is_off() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let m = &mut memory;
        let event = wide(m, 0x7000, "APPCRASH");
        assert_eq!(call(&ctx, m, "WerReportCreate", &[event, 2, 0, 0x6000]), Some(S_OK));
        let handle = m.read_u32(0x6000).unwrap();
        assert_ne!(handle, 0);
        assert_eq!(call(&ctx, m, "WerReportCreate", &[event, 9, 0, 0x6008]), Some(E_INVALIDARG), "no such report type");
        assert_eq!(call(&ctx, m, "WerReportCreate", &[0, 2, 0, 0x6008]), Some(E_INVALIDARG));
        let (label, value) = (wide(m, 0x7100, "AppName"), wide(m, 0x7200, "crash.exe"));
        assert_eq!(call(&ctx, m, "WerReportSetParameter", &[handle as u64, 0, label, value]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerReportSetParameter", &[handle as u64, 10, label, value]), Some(E_INVALIDARG));
        assert_eq!(call(&ctx, m, "WerReportSetParameter", &[0x1234, 0, label, value]), Some(E_HANDLE));
        assert_eq!(call(&ctx, m, "WerReportAddDump", &[handle as u64, u32::MAX as u64, 0xFFFF_FFFE, 2, 0, 0, 0]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerReportAddDump", &[handle as u64, u32::MAX as u64, 0xFFFF_FFFE, 7, 0, 0, 0]), Some(E_INVALIDARG));
        assert_eq!(call(&ctx, m, "WerReportSetUIOption", &[handle as u64, 1, value]), Some(S_OK));
        {
            let shared = ctx.shared.borrow();
            let report = &shared.nt6.wer.reports[&handle];
            assert_eq!((report.event.as_str(), report.kind, report.dump), ("APPCRASH", 2, Some(2)));
            assert_eq!(report.parameters[&0], ("AppName".to_string(), "crash.exe".to_string()));
        }
        let _ = m.write_u32(0x6100, 0xFFFF);
        assert_eq!(call(&ctx, m, "WerReportSubmit", &[handle as u64, 4, 0, 0x6100]), Some(S_OK));
        assert_eq!(m.read_u32(0x6100), Some(WER_DISABLED));
        assert_eq!(call(&ctx, m, "WerReportCloseHandle", &[handle as u64]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerReportCloseHandle", &[handle as u64]), Some(E_INVALIDARG));
        assert_eq!(call(&ctx, m, "WerReportSubmit", &[handle as u64, 4, 0, 0x6100]), Some(E_HANDLE));
    }

    #[test]
    fn an_excluded_application_is_listed_in_the_registry() {
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let _drive = crate::win32::crt::TestDir::drive("wer-excluded");
        let m = &mut memory;
        let program = wide(m, 0x7000, "C:\\Program Files\\App\\crash.exe");
        assert_eq!(call(&ctx, m, "WerAddExcludedApplication", &[program, 0]), Some(S_OK));
        let key = format!("HKEY_CURRENT_USER\\{WER_KEY}\\ExcludedApplications");
        assert_eq!(crate::win32::registry::query(&key, "crash.exe"), Some((4, 1u32.to_le_bytes().to_vec())));
        let settings = crate::win32::werfault::settings("CRASH.EXE", &|t| t.to_string());
        assert!(settings.excluded);
        assert_eq!(call(&ctx, m, "WerRemoveExcludedApplication", &[program, 0]), Some(S_OK));
        assert_eq!(call(&ctx, m, "WerRemoveExcludedApplication", &[program, 0]), Some(E_NOT_FOUND));
        assert!(!crate::win32::werfault::settings("CRASH.EXE", &|t| t.to_string()).excluded);
        assert_eq!(call(&ctx, m, "WerAddExcludedApplication", &[0, 0]), Some(E_INVALIDARG));
    }

    #[test]
    fn every_wer_function_has_its_argument_count() {
        for (name, count) in [
            ("WerRegisterMemoryBlock", 2), ("WerUnregisterMemoryBlock", 1), ("WerSetFlags", 1), ("WerGetFlags", 2),
            ("WerRegisterFile", 3), ("WerReportCreate", 4), ("WerReportAddDump", 7), ("WerReportSubmit", 4),
            ("WerReportCloseHandle", 1), ("WerAddExcludedApplication", 2), ("WerUnregisterAppLocalDump", 0),
        ] {
            assert_eq!(arg_count(name), Some(count), "{name}");
        }
        assert_eq!(arg_count("WerRegisterRuntimeExceptionModule"), None, "NT's own");
    }
}

#[cfg(test)]
#[path = "wer/high_tests.rs"]
mod high_tests;
