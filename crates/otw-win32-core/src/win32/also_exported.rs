//! Functions Windows exports from more DLLs than the one OTW has them in
//! (#2486).
//!
//! OTW counts and calls a function for the DLL it wrote it for: the
//! registry's for ADVAPI32, Uniscribe's for USP10, the shell's for
//! SHELL32. Windows exports many of them from other DLLs too (KERNEL32
//! and KERNELBASE have the registry's, GDI32 has Uniscribe's since
//! Windows 10, `gdi32full.dll` everything GDI32 has, NCRYPT forwards
//! BCRYPT's, `windows.storage.dll` holds what SHELL32 forwards), and a
//! program that imports one from there, or asks GetProcAddress for it,
//! found nothing. The tables here say which DLL's function such a name
//! is: the import and the GetProcAddress ask are answered as that DLL's
//! (`ApiContext::resolve`, `kernel32::dynamic_thunk`), so both run the
//! same code.
//!
//! Which names: those of Windows' export lists
//! (`scripts/api-inventory/exports`) that OTW has in another DLL and are
//! the same function there. `scripts/api-inventory.py` reads these tables
//! (`also_exported`) for `system_exports.txt`, and
//! `src/leaves/system_exports_tests.rs` holds both to what OTW serves.
//! A function that is another one under the same name (KERNELBASE's own
//! C runtime, TBS's GetDeviceID) is not here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A DLL whose every function by name is another DLL's: (the DLL, the
/// one OTW serves them as).
const WHOLE: &[(&str, &str)] = &[
    // GDI32's functions live in gdi32full.dll since Windows 10 (GDI32
    // forwards to it), with Uniscribe's.
    ("gdi32full.dll", "GDI32.dll"),
];

/// (The DLL Windows exports them from too, the DLL OTW serves them as,
/// the functions in byte order).
const ALSO: &[(&str, &str, &[&str])] = &[
    // The registry's, which KERNEL32 and KERNELBASE export since Windows 7.
    ("kernel32.dll", "ADVAPI32.dll", &[
        "RegCloseKey", "RegCreateKeyExA", "RegCreateKeyExW", "RegDeleteKeyExA", "RegDeleteKeyExW", "RegDeleteTreeA",
        "RegDeleteTreeW", "RegDeleteValueA", "RegDeleteValueW", "RegEnumKeyExA", "RegEnumKeyExW", "RegEnumValueA",
        "RegEnumValueW", "RegFlushKey", "RegLoadKeyA", "RegLoadKeyW", "RegLoadMUIStringA", "RegLoadMUIStringW",
        "RegNotifyChangeKeyValue", "RegOpenCurrentUser", "RegOpenKeyExA", "RegOpenKeyExW", "RegQueryInfoKeyA",
        "RegQueryInfoKeyW", "RegQueryValueExA", "RegQueryValueExW", "RegSaveKeyExA", "RegSaveKeyExW", "RegSetValueExA",
        "RegSetValueExW", "RegUnLoadKeyA", "RegUnLoadKeyW",
    ]),
    ("kernelbase.dll", "ADVAPI32.dll", &[
        "RegCloseKey", "RegCreateKeyExA", "RegCreateKeyExW", "RegDeleteKeyExA", "RegDeleteKeyExW", "RegDeleteTreeA",
        "RegDeleteTreeW", "RegDeleteValueA", "RegDeleteValueW", "RegEnumKeyExA", "RegEnumKeyExW", "RegEnumValueA",
        "RegEnumValueW", "RegFlushKey", "RegLoadKeyA", "RegLoadKeyW", "RegLoadMUIStringA", "RegLoadMUIStringW",
        "RegNotifyChangeKeyValue", "RegOpenCurrentUser", "RegOpenKeyExA", "RegOpenKeyExW", "RegQueryInfoKeyA",
        "RegQueryInfoKeyW", "RegQueryValueExA", "RegQueryValueExW", "RegSaveKeyExA", "RegSaveKeyExW", "RegSetKeyValueA",
        "RegSetKeyValueW", "RegSetValueExA", "RegSetValueExW", "RegUnLoadKeyA", "RegUnLoadKeyW",
    ]),
    // What KERNELBASE holds of USER32, VERSION, SHLWAPI and SHELL32.
    ("kernelbase.dll", "USER32.dll", &[
        "CharLowerA", "CharLowerBuffA", "CharNextA", "CharPrevA", "CharUpperA", "CharUpperBuffA", "LoadStringA",
        "LoadStringW",
    ]),
    ("kernelbase.dll", "VERSION.dll", &[
        "GetFileVersionInfoA", "GetFileVersionInfoExA", "GetFileVersionInfoExW", "GetFileVersionInfoSizeA",
        "GetFileVersionInfoSizeExA", "GetFileVersionInfoSizeExW", "GetFileVersionInfoSizeW", "GetFileVersionInfoW",
        "VerQueryValueA", "VerQueryValueW",
    ]),
    ("kernelbase.dll", "SHLWAPI.dll", &["SHRegGetBoolUSValueA", "StrStrIA", "StrStrIW", "StrStrW"]),
    ("kernelbase.dll", "SHELL32.dll", &["SHCoCreateInstance"]),
    // The universal C runtime's that OTW has in MSVCRT alone and that
    // keep no state of the runtime's: C++ exceptions. (Its multibyte
    // functions follow the runtime's own code page, `_expand` and
    // `_mbsdup` its heap: not MSVCRT's.)
    ("ucrtbase.dll", "MSVCRT.dll", &[
        "_CxxThrowException", "__CxxFrameHandler", "__CxxFrameHandler2", "__CxxFrameHandler3", "__CxxFrameHandler4",
        "__uncaught_exception", "__uncaught_exceptions", "_except_handler4_common",
    ]),
    // `setjmp` as a function (64-bit alone): the compiler's
    // `__intrinsic_setjmp`, which MSVCRT has as `setjmp` (#2489).
    ("ucrtbase.dll", "MSVCRT.dll", &["setjmp"]),
    // The C runtime's own that the older C++ runtime exports (it forwards
    // seven of them to MSVCRT and has `towctrans`, `wctrans` and `wctype`
    // itself, #2489).
    ("msvcp60.dll", "MSVCRT.dll", &[
        "btowc", "mbrlen", "mbrtowc", "mbsrtowcs", "towctrans", "wcrtomb", "wcsrtombs", "wctob", "wctrans", "wctype",
    ]),
    // The old iostream library's class `exception`: the same class as
    // MSVCRT's, field by field (#2489). (Not its vtable, a variable.)
    ("msvcirt.dll", "MSVCRT.dll", &[
        "??0exception@@QAE@ABQBD@Z", "??0exception@@QAE@ABV0@@Z", "??0exception@@QAE@XZ", "??0exception@@QEAA@AEBQEBD@Z",
        "??0exception@@QEAA@AEBV0@@Z", "??0exception@@QEAA@XZ", "??1exception@@UAE@XZ", "??1exception@@UEAA@XZ",
        "??4exception@@QAEAAV0@ABV0@@Z", "??4exception@@QEAAAEAV0@AEBV0@@Z", "??_Eexception@@UAEPAXI@Z",
        "??_Gexception@@UAEPAXI@Z", "?what@exception@@UBEPBDXZ", "?what@exception@@UEBAPEBDXZ",
    ]),
    // Uniscribe: USP10's before Windows 10, GDI32's too since.
    ("gdi32.dll", "USP10.dll", &[
        "ScriptApplyDigitSubstitution", "ScriptBreak", "ScriptCPtoX", "ScriptCacheGetHeight", "ScriptFreeCache",
        "ScriptGetCMap", "ScriptGetFontAlternateGlyphs", "ScriptGetFontFeatureTags", "ScriptGetFontLanguageTags",
        "ScriptGetFontProperties", "ScriptGetFontScriptTags", "ScriptGetGlyphABCWidth", "ScriptGetLogicalWidths",
        "ScriptGetProperties", "ScriptIsComplex", "ScriptItemize", "ScriptItemizeOpenType", "ScriptJustify", "ScriptLayout",
        "ScriptPlace", "ScriptPlaceOpenType", "ScriptPositionSingleGlyph", "ScriptRecordDigitSubstitution", "ScriptShape",
        "ScriptShapeOpenType", "ScriptStringAnalyse", "ScriptStringCPtoX", "ScriptStringFree",
        "ScriptStringGetLogicalWidths", "ScriptStringGetOrder", "ScriptStringOut", "ScriptStringValidate",
        "ScriptStringXtoCP", "ScriptString_pLogAttr", "ScriptString_pSize", "ScriptString_pcOutChars",
        "ScriptSubstituteSingleGlyph", "ScriptTextOut", "ScriptXtoCP",
    ]),
    // BCRYPT's, which NCRYPT forwards.
    ("ncrypt.dll", "bcrypt.dll", &[
        "BCryptCloseAlgorithmProvider", "BCryptCreateHash", "BCryptDecrypt", "BCryptDeriveKey", "BCryptDeriveKeyPBKDF2",
        "BCryptDestroyHash", "BCryptDestroyKey", "BCryptDestroySecret", "BCryptDuplicateHash", "BCryptDuplicateKey",
        "BCryptEncrypt", "BCryptEnumContextFunctions", "BCryptExportKey", "BCryptFinalizeKeyPair", "BCryptFinishHash",
        "BCryptFreeBuffer", "BCryptGenerateKeyPair", "BCryptGenerateSymmetricKey", "BCryptGetFipsAlgorithmMode",
        "BCryptGetProperty", "BCryptHash", "BCryptHashData", "BCryptImportKey", "BCryptImportKeyPair",
        "BCryptKeyDerivation", "BCryptOpenAlgorithmProvider", "BCryptSecretAgreement", "BCryptSetProperty",
        "BCryptVerifySignature",
    ]),
    // The shell's functions that live in windows.storage.dll since
    // Windows 10 (SHELL32 forwards them).
    ("windows.storage.dll", "SHELL32.dll", &[
        "DAD_AutoScroll", "DAD_DragEnterEx", "DAD_SetDragImage", "DAD_ShowDragImage", "DragAcceptFiles", "DragFinish",
        "FindExecutableA", "FindExecutableW", "ILAppendID", "ILClone", "ILCloneFirst", "ILCombine", "ILCreateFromPathA",
        "ILCreateFromPathW", "ILFindChild", "ILFindLastID", "ILGetNext", "ILGetSize", "ILIsEqual", "ILIsParent",
        "ILRemoveLastID", "ILSaveToStream", "OpenRegStream", "ParseField", "PathCleanupSpec", "PathIsExe",
        "PathYetAnotherMakeUniqueName", "SHAlloc", "SHBindToParent", "SHCLSIDFromString", "SHChangeNotifyDeregister",
        "SHChangeNotifyRegister", "SHCloneSpecialIDList", "SHCreateDirectory", "SHCreateDirectoryExA",
        "SHCreateDirectoryExW", "SHCreateStdEnumFmtEtc", "SHFindFiles", "SHFree", "SHGetDataFromIDListA",
        "SHGetFolderPathA", "SHGetPathFromIDListA", "SHGetRealIDL", "SHGetSetSettings", "SHGetSpecialFolderPathA",
        "SHILCreateFromPath", "SHRestricted", "SHSimpleIDListFromPath", "ShellExecuteA", "Shell_GetCachedImageIndex",
        "Shell_GetImageLists", "Shell_MergeMenus",
    ]),
    // SHLWAPI's string searches SHELL32 exports too; the proxy stub
    // buffer's methods and the error object combase and OLE32 hold.
    ("shell32.dll", "SHLWAPI.dll", &["StrStrIA", "StrStrIW", "StrStrW"]),
    ("combase.dll", "RPCRT4.dll", &[
        "CStdStubBuffer_AddRef", "CStdStubBuffer_Connect", "CStdStubBuffer_CountRefs",
        "CStdStubBuffer_DebugServerQueryInterface", "CStdStubBuffer_DebugServerRelease", "CStdStubBuffer_Disconnect",
        "CStdStubBuffer_Invoke", "CStdStubBuffer_IsIIDSupported", "CStdStubBuffer_QueryInterface",
        "NdrCStdStubBuffer_Release",
    ]),
    ("combase.dll", "OLEAUT32.dll", &["CreateErrorInfo"]),
    ("ole32.dll", "OLEAUT32.dll", &["CreateErrorInfo"]),
];

fn is_set(dll: &str) -> bool {
    dll.get(..7).is_some_and(|start| start.eq_ignore_ascii_case("api-ms-") || start.eq_ignore_ascii_case("ext-ms-"))
}

/// [`ALSO`]'s answer for `dll` itself.
fn named(dll: &str, name: &str) -> Option<&'static str> {
    ALSO.iter().find(|(from, _, names)| from.eq_ignore_ascii_case(dll) && names.binary_search(&name).is_ok()).map(|row| row.1)
}

/// The DLL OTW serves `dll!name` as, where that is another one than
/// `dll` (or the API set's host): None for a function `dll` has itself,
/// and for an ordinal (`#17`), which is each DLL's own.
pub fn owner(dll: &str, name: &str) -> Option<&'static str> {
    if name.starts_with('#') {
        return None;
    }
    if let Some((_, whole)) = WHOLE.iter().find(|(from, _)| from.eq_ignore_ascii_case(dll)) {
        return Some(named(whole, name).unwrap_or(whole));
    }
    if let Some(owner) = named(dll, name) {
        return Some(owner);
    }
    if !is_set(dll) {
        return None;
    }
    // An API set's function is its host's; the sets OTW serves as
    // KERNEL32's are KERNELBASE's on Windows.
    let host = crate::win32::api_set_host(dll)?;
    named(host, name).or_else(|| host.eq_ignore_ascii_case("KERNEL32.dll").then(|| named("kernelbase.dll", name)).flatten())
}

/// The DLL a GetProcAddress of `dll!name` is answered as: the function's
/// owner ([`owner`]), else the DLL whose functions `dll` has
/// (`api_set_host`: KERNELBASE's are KERNEL32's), else `dll`. A COM entry
/// point is each DLL's own (combase has no DllRegisterServer, #2488).
pub fn host<'a>(dll: &'a str, name: &str) -> &'a str {
    if crate::win32::nt6::classobj::is_entry(name) {
        return dll;
    }
    owner(dll, name).or_else(|| crate::win32::api_set_host(dll)).unwrap_or(dll)
}

/// The two tables, for `src/leaves/also_exported_tests.rs` (where every
/// DLL family is registered): the whole DLLs, and the rows of names.
pub fn tables() -> (&'static [(&'static str, &'static str)], &'static [(&'static str, &'static str, &'static [&'static str])]) {
    (WHOLE, ALSO)
}
