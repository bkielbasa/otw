//! NTDLL's `Zw` names (#2255). In user mode `ZwClose` and `NtClose` are
//! two names of one system service, with one address (the Windows Driver
//! Kit, "Using Nt and Zw Versions of the Native System Services
//! Routines"): an import of a `Zw` name, and a GetProcAddress of it, is
//! the `Nt` function's (`ole::import_as_named`, where every import's name
//! is looked up).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use std::sync::OnceLock;

/// The `Zw` names answered so, in byte order: those Windows exports whose
/// `Nt` function OTW has. (The ones with a match arm beside their `Nt`
/// name in the function's own file are not here. `zwnames_tests.rs` finds
/// a missing one.)
const ZW: &[&str] = &[
    "ZwAccessCheck", "ZwAdjustPrivilegesToken", "ZwAlertThread", "ZwAllocateLocallyUniqueId", "ZwAllocateVirtualMemory",
    "ZwAssignProcessToJobObject", "ZwCancelIoFile", "ZwCancelIoFileEx", "ZwCancelTimer", "ZwClearEvent", "ZwClose",
    "ZwCreateDirectoryObject", "ZwCreateEvent", "ZwCreateFile", "ZwCreateIoCompletion", "ZwCreateKey", "ZwCreateLowBoxToken",
    "ZwCreateMutant", "ZwCreateSection", "ZwCreateSemaphore", "ZwCreateSymbolicLinkObject", "ZwCreateThreadEx", "ZwCreateTimer",
    "ZwDelayExecution", "ZwDeleteFile", "ZwDeleteValueKey", "ZwDeviceIoControlFile", "ZwDuplicateObject", "ZwDuplicateToken",
    "ZwFilterToken", "ZwFlushKey", "ZwFlushProcessWriteBuffers", "ZwFreeVirtualMemory", "ZwFsControlFile", "ZwGetContextThread",
    "ZwGetCurrentProcessorNumber", "ZwImpersonateAnonymousToken", "ZwIsProcessInJob", "ZwLockFile", "ZwLockVirtualMemory",
    "ZwMapViewOfSection", "ZwOpenDirectoryObject", "ZwOpenEvent", "ZwOpenFile", "ZwOpenKey", "ZwOpenKeyEx", "ZwOpenMutant",
    "ZwOpenProcess", "ZwOpenProcessToken", "ZwOpenProcessTokenEx", "ZwOpenSection", "ZwOpenSemaphore", "ZwOpenSymbolicLinkObject",
    "ZwOpenThread", "ZwOpenThreadToken", "ZwOpenThreadTokenEx", "ZwPowerInformation", "ZwPrivilegeCheck", "ZwProtectVirtualMemory",
    "ZwPulseEvent", "ZwQueryAttributesFile", "ZwQueryDefaultLocale", "ZwQueryDefaultUILanguage", "ZwQueryDirectoryFile",
    "ZwQueryDirectoryObject", "ZwQueryEvent", "ZwQueryFullAttributesFile", "ZwQueryInformationJobObject",
    "ZwQueryInformationProcess", "ZwQueryInformationThread", "ZwQueryInformationToken", "ZwQueryInstallUILanguage", "ZwQueryMutant",
    "ZwQueryObject", "ZwQueryPerformanceCounter", "ZwQuerySection", "ZwQuerySecurityObject", "ZwQuerySemaphore",
    "ZwQuerySymbolicLinkObject", "ZwQuerySystemTime", "ZwQueryTimer", "ZwQueryTimerResolution", "ZwQueryVirtualMemory",
    "ZwQueueApcThread", "ZwReadFile", "ZwReadVirtualMemory", "ZwReleaseMutant", "ZwReleaseSemaphore", "ZwRemoveIoCompletion",
    "ZwRenameKey", "ZwResetEvent", "ZwResumeProcess", "ZwResumeThread", "ZwSetContextThread", "ZwSetEvent",
    "ZwSetInformationJobObject", "ZwSetInformationProcess", "ZwSetInformationThread", "ZwSetInformationToken", "ZwSetIoCompletion",
    "ZwSetSecurityObject", "ZwSetThreadExecutionState", "ZwSetTimer", "ZwSetTimerResolution", "ZwSignalAndWaitForSingleObject",
    "ZwSuspendProcess", "ZwSuspendThread", "ZwTerminateJobObject", "ZwTerminateThread", "ZwTestAlert", "ZwUnlockFile",
    "ZwUnlockVirtualMemory", "ZwUnmapViewOfSection", "ZwWaitForSingleObject", "ZwWriteFile", "ZwWriteVirtualMemory",
    "ZwYieldExecution",
];

/// Where `name` is in [`ZW`]. (A counting function by its name:
/// `scripts/api-inventory.py` takes the list from it.)
fn counted(name: &str) -> Option<usize> {
    ZW.binary_search(&name).ok()
}

/// The `Nt` function's import of `import`, if that is one of its `Zw`
/// name: asked for every call, so the two letters first, and the names
/// made once.
pub fn nt_import(import: &ImportName) -> Option<&'static ImportName> {
    static NT: OnceLock<Vec<ImportName>> = OnceLock::new();
    let name = import.as_str().filter(|name| name.starts_with("Zw"))?;
    let index = counted(name)?;
    NT.get_or_init(|| ZW.iter().map(|zw| ImportName::ByName(format!("Nt{}", &zw[2..]))).collect()).get(index)
}

#[cfg(test)]
#[path = "zwnames_tests.rs"]
mod tests;
