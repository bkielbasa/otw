//! Every function here is reached by a 32-bit and a 64-bit program's
//! import, with the arguments these functions take (no other handler
//! answering the name first).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{kernel::pe::ImportName, win32::ApiContext};

/// The functions, by the DLL that exports them.
const ADDED: &[(&str, &[&str])] = &[
    ("KERNEL32.dll", &[
        "AddAtomW", "AppPolicyGetClrCompat", "AppPolicyGetCreateFileAccess", "AppPolicyGetLifecycleManagement",
        "AppPolicyGetMediaFoundationCodecLoading", "AppPolicyGetProcessTerminationMethod",
        "AppPolicyGetShowDeveloperDiagnostic", "AppPolicyGetThreadInitializationType", "AppPolicyGetWindowingModel",
        "ConvertDefaultLocale", "CopyFileExA", "CreateDirectoryExA", "CreateDirectoryExW", "CreateSemaphoreExA",
        "DecodeSystemPointer", "EncodeSystemPointer", "FindAtomW", "GetApplicationUserModelId", "GetAtomNameW",
        "GetCompressedFileSizeA", "GetFileAttributesExA", "GetFinalPathNameByHandleA", "GetFirmwareType",
        "GetMaximumProcessorGroupCount", "GetNumaAvailableMemoryNode", "GetNumaAvailableMemoryNodeEx",
        "GetNumaNodeProcessorMaskEx", "GetNumaProximityNode", "GetNumaProximityNodeEx", "GetNumberFormatEx",
        "GetPackageFamilyName", "GetPackageFullName", "GetPhysicallyInstalledSystemMemory",
        "GetSystemDefaultLocaleName", "GetTempPath2A", "GlobalGetAtomNameW", "IsProcessCritical", "RestoreLastError",
        "WTSGetActiveConsoleSessionId", "lstrcat", "lstrcmp", "lstrcmpi", "lstrcpy", "lstrcpyn", "lstrlen",
    ]),
    ("KERNEL32.dll", &[
        "GetDllDirectoryA", "GetDllDirectoryW", "GetProcessPriorityBoost", "GetThreadErrorMode",
        "GetThreadPriorityBoost", "SetProcessPriorityBoost", "SetSearchPathMode", "SetThreadPriorityBoost",
    ]),
    ("USER32.dll", &[
        "CharToOemBuffA", "CharToOemBuffW", "DisableProcessWindowsGhosting", "EnumDesktopWindows", "GetClassWord",
        "GetInputState", "GetPhysicalCursorPos", "GetSystemDpiForProcess", "GetWindowModuleFileNameA",
        "GetWindowModuleFileNameW", "IsCharAlphaA", "IsCharAlphaNumericA", "IsCharLowerA", "IsCharUpperA",
        "IsWow64Message", "LookupIconIdFromDirectory", "MessageBoxExA", "MessageBoxExW", "OemToCharBuffA",
        "OemToCharBuffW", "RealGetWindowClassA", "RealGetWindowClassW",
    ]),
    ("SHLWAPI.dll", &[
        "ChrCmpIA", "ChrCmpIW", "IsCharSpaceA", "IsCharSpaceW", "SHAnsiToAnsi", "SHAnsiToUnicode", "SHUnicodeToAnsi",
        "SHUnicodeToUnicode", "StrCSpnA", "StrCSpnIA", "StrCSpnIW", "StrCSpnW", "StrCatBuffA", "StrCatBuffW",
        "StrCatW", "StrCmpCA", "StrCmpCW", "StrCmpICA", "StrCmpICW", "StrCmpNA", "StrCmpNCA", "StrCmpNCW", "StrCmpNIA",
        "StrCmpNICA", "StrCmpNICW", "StrCpyNW", "StrCpyW", "StrDupA", "StrDupW", "StrNCatA", "StrNCatW", "StrSpnA",
        "StrIsIntlEqualA", "StrIsIntlEqualW", "StrSpnW", "StrTrimA", "StrTrimW", "wnsprintfA", "wnsprintfW", "wvnsprintfA", "wvnsprintfW",
    ]),
    ("SHLWAPI.dll", &[
        "PathAddBackslashA", "PathAddExtensionA", "PathAddExtensionW", "PathAppendA", "PathBuildRootA",
        "PathBuildRootW", "PathCanonicalizeA", "PathCombineA", "PathCommonPrefixA", "PathCommonPrefixW",
        "PathFileExistsA", "PathFindExtensionA", "PathFindFileNameA", "PathFindNextComponentA",
        "PathFindNextComponentW", "PathGetArgsA", "PathGetArgsW", "PathGetDriveNumberA", "PathIsDirectoryA",
        "PathIsDirectoryEmptyA", "PathIsDirectoryEmptyW", "PathIsDirectoryW", "PathIsFileSpecA", "PathIsFileSpecW",
        "PathIsNetworkPathA", "PathIsPrefixA", "PathIsPrefixW", "PathIsRelativeA", "PathIsSameRootA",
        "PathIsSameRootW", "PathIsUNCA", "PathIsUNCServerA", "PathIsUNCServerShareA", "PathIsUNCServerShareW",
        "PathIsUNCServerW", "PathIsURLA", "PathMatchSpecA", "PathQuoteSpacesA", "PathRemoveArgsA", "PathRemoveArgsW",
        "PathRemoveBackslashA", "PathRemoveBlanksA", "PathRemoveBlanksW", "PathRemoveExtensionA",
        "PathRemoveFileSpecA", "PathRenameExtensionA", "PathRenameExtensionW", "PathSkipRootA", "PathSkipRootW",
        "PathStripPathA", "PathStripToRootA", "PathUnquoteSpacesA",
    ]),
    ("SHLWAPI.dll", &[
        "SHCreateMemStream", "SHEnumKeyExA", "SHEnumKeyExW", "SHEnumValueA", "SHEnumValueW", "SHQueryInfoKeyA",
        "SHQueryInfoKeyW",
    ]),
    ("SHELL32.dll", &[
        "DoEnvironmentSubstA", "DoEnvironmentSubstW", "DragQueryFile", "DuplicateIcon", "ExtractIconEx", "IsLFNDriveA",
        "IsLFNDriveW", "SHAddToRecentDocs", "SHGetFolderLocation",
    ]),
    ("ADVAPI32.dll", &[
        "EqualPrefixSid", "GetSidLengthRequired", "InitializeSid", "RegDeleteKeyValueA", "RegDeleteKeyValueW",
    ]),
    ("USERENV.dll", &[
        "CreateEnvironmentBlock", "DestroyEnvironmentBlock", "GetAllUsersProfileDirectoryA",
        "GetAllUsersProfileDirectoryW", "GetDefaultUserProfileDirectoryA", "GetDefaultUserProfileDirectoryW",
        "GetProfileType", "GetProfilesDirectoryA", "GetProfilesDirectoryW",
    ]),
];

#[test]
fn every_function_is_reached_from_32_and_64_bit_imports() {
    let x64 = ApiContext::default();
    x64.shared.borrow_mut().x64 = true;
    let mut count = 0;
    for &(dll, names) in ADDED {
        for &name in names {
            let import = ImportName::ByName(name.into());
            let ours = super::arg_count(name);
            assert!(ours.is_some(), "{name}");
            assert_eq!(crate::win32::arg_count(dll, &import), ours, "{dll}!{name}: 32-bit");
            assert!(crate::win32::x64::arg_count(&x64, dll, &import).is_some(), "{dll}!{name}: 64-bit");
            count += 1;
        }
    }
    assert_eq!(count, 198);
}
