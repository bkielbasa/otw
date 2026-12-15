//! What DLLs of CryptoAPI register about themselves, in the registry, as
//! Windows keeps it: CRYPT32's OID functions (CryptRegisterOIDFunction,
//! CryptUnregisterOIDFunction) and WinTrust's action providers
//! (WintrustAddActionID, WintrustRemoveActionID), the default action of
//! a usage (WintrustAddDefaultForUsage) and Authenticode's policy flags
//! (WintrustGetRegPolicyFlags, WintrustSetRegPolicyFlags); CRYPT32's
//! subject interface packages (CryptSIPAddProvider, ...) and default OID
//! DLLs (CryptRegisterDefaultOIDFunction, ...). A DLL that installs its OID
//! functions in its process (CryptInitOIDFunctionSet,
//! CryptInstallOIDFunctionAddress) is told it did. OTW does not load the
//! functions registered so; a DLL's DllRegisterServer writes them and
//! succeeds. IE5's CRYPTDLG.DLL looks the CRYPT32 ones up with
//! GetProcAddress and calls what it got without checking it: a NULL was a
//! call of address 0 in its DllRegisterServer (#388).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{nt6::read_text, registry, ApiContext, ApiOutcome, GuestMemory};

const ERROR_INVALID_PARAMETER: u32 = 87;
const E_INVALIDARG: u32 = 0x8007_0057;

/// Where CryptRegisterOIDFunction keeps a function.
const OID_KEY: &str = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Cryptography\\OID";
/// Where WintrustAddActionID keeps an action's providers.
const TRUST_KEY: &str = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Cryptography\\Providers\\Trust";

/// Where WintrustSetRegPolicyFlags keeps the flags (HKCU).
const POLICY_KEY: &str = "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\WinTrust\\Trust Providers\\Software Publishing";
/// WTPF_OFFLINEOK_IND | _COM | WTPF_OFFLINEOKNBU_IND | _COM |
/// WTPF_IGNOREREVOCATIONONTS: what a user starts with.
const DEFAULT_POLICY: u32 = 0x0002_003C;

/// SIP_ADD_NEWPROVIDER's functions after its DLL and magic number (by
/// their offsets), with the key each is registered under.
const SIP_FUNCTIONS: [(u32, &str); 7] = [
    (16, "CryptSIPDllIsMyFileType"),
    (20, "CryptSIPDllGetSignedDataMsg"),
    (24, "CryptSIPDllPutSignedDataMsg"),
    (28, "CryptSIPDllCreateIndirectData"),
    (32, "CryptSIPDllVerifyIndirectData"),
    (36, "CryptSIPDllRemoveSignedDataMsg"),
    (40, "CryptSIPDllIsMyFileType2"),
];

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_FILE_EXISTS: u32 = 80;
const REG_MULTI_SZ: u32 = 7;

/// The DLLs of a default OID function's list (REG_MULTI_SZ).
fn dll_list(key: &str) -> Vec<String> {
    registry::query(key, "Dll")
        .map(|(_, data)| data.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect())
        .unwrap_or_default()
}

fn set_dll_list(key: &str, list: &[String]) {
    let mut data: Vec<u8> = list.iter().flat_map(|dll| dll.bytes().chain([0])).collect();
    data.push(0);
    registry::set(key, "Dll", REG_MULTI_SZ, &data);
}

/// CRYPT_REGISTER_ACTIONID's providers, in order, by the key each is under.
const PROVIDERS: [&str; 8] =
    ["Initialization", "Message", "Signature", "Certificate", "CertCheck", "FinalPolicy", "DiagnosticPolicy", "Cleanup"];

pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    match (crate::win32::AsciiLower::new(dll).as_str(), name) {
        ("crypt32.dll", "CryptRegisterOIDFunction") => Some(5),
        ("crypt32.dll", "CryptUnregisterOIDFunction") => Some(3),
        ("crypt32.dll", "CryptRegisterDefaultOIDFunction") => Some(4),
        ("crypt32.dll", "CryptUnregisterDefaultOIDFunction") => Some(3),
        ("crypt32.dll", "CryptSIPAddProvider") => Some(1),
        ("crypt32.dll", "CryptSIPRemoveProvider") => Some(1),
        ("crypt32.dll", "CryptInitOIDFunctionSet") => Some(2),
        ("crypt32.dll", "CryptInstallOIDFunctionAddress") => Some(6),
        ("crypt32.dll", "CryptFreeOIDFunctionAddress") => Some(2),
        ("wintrust.dll", "WintrustAddActionID") => Some(3),
        ("wintrust.dll", "WintrustRemoveActionID") => Some(1),
        ("wintrust.dll", "WintrustAddDefaultForUsage") => Some(2),
        ("wintrust.dll", "WintrustGetRegPolicyFlags") => Some(1),
        ("wintrust.dll", "WintrustSetRegPolicyFlags") => Some(1),
        _ => None,
    }
}

/// The key of an OID function: `EncodingType n\function\OID`; an OID
/// below 0x10000 is a number (`#n`).
fn oid_key(memory: &mut dyn GuestMemory, encoding: u32, function: u32, oid: u32) -> String {
    let oid = if oid < 0x1_0000 { format!("#{oid}") } else { read_text(memory, oid, false) };
    function_key(memory, encoding, function, &oid)
}

/// `EncodingType n\function\last`.
fn function_key(memory: &mut dyn GuestMemory, encoding: u32, function: u32, last: &str) -> String {
    format!("{OID_KEY}\\EncodingType {}\\{}\\{last}", encoding & 0xFFFF, read_text(memory, function, false))
}

fn guid_at(memory: &mut dyn GuestMemory, va: u32) -> Option<String> {
    let bytes = memory.read_bytes(va, 16)?;
    Some(crate::win32::shell::guid_text(&bytes))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(dll, name)?;
    if args.len() < count {
        return None;
    }
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::new(0, count))
    };
    let done = Some(ApiOutcome::new(1, count));
    match name {
        // (encoding, function name, OID, DLL (UTF-16), function's name in it)
        "CryptRegisterOIDFunction" => {
            // Windows does nothing without a DLL.
            if args[3] == 0 {
                return done;
            }
            if args[1] == 0 || args[2] == 0 {
                return fail(E_INVALIDARG);
            }
            let key = oid_key(memory, args[0], args[1], args[2]);
            let dll = read_text(memory, args[3], true);
            registry::set_string(&key, "Dll", dll.as_bytes());
            if args[4] != 0 {
                let function = read_text(memory, args[4], false);
                registry::set_string(&key, "FuncName", function.as_bytes());
            }
            done
        }
        // (encoding, function name, OID)
        "CryptUnregisterOIDFunction" => {
            if args[1] == 0 || args[2] == 0 {
                return fail(E_INVALIDARG);
            }
            registry::delete_key(&oid_key(memory, args[0], args[1], args[2]));
            done
        }
        // (encoding, function name, index, DLL (UTF-16)): the DLL in the
        // function's DEFAULT list, at `index` (0xFFFFFFFF: the end).
        "CryptRegisterDefaultOIDFunction" => {
            if args[1] == 0 || args[3] == 0 {
                return fail(E_INVALIDARG);
            }
            let key = function_key(memory, args[0], args[1], "DEFAULT");
            let dll = read_text(memory, args[3], true);
            let mut list = dll_list(&key);
            if list.iter().any(|d| d.eq_ignore_ascii_case(&dll)) {
                return fail(ERROR_FILE_EXISTS);
            }
            let at = (args[2] as usize).min(list.len());
            list.insert(at, dll);
            set_dll_list(&key, &list);
            done
        }
        "CryptUnregisterDefaultOIDFunction" => {
            if args[1] == 0 || args[2] == 0 {
                return fail(E_INVALIDARG);
            }
            let key = function_key(memory, args[0], args[1], "DEFAULT");
            let dll = read_text(memory, args[2], true);
            let mut list = dll_list(&key);
            let before = list.len();
            list.retain(|d| !d.eq_ignore_ascii_case(&dll));
            if list.len() == before {
                return fail(ERROR_FILE_NOT_FOUND);
            }
            set_dll_list(&key, &list);
            done
        }
        // (SIP_ADD_NEWPROVIDER*): each function under its key and the
        // subject's GUID, as `Dll` and `FuncName`.
        "CryptSIPAddProvider" => {
            let field = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32(args[0] + offset).unwrap_or(0);
            if args[0] == 0 || field(memory, 0) < 44 || (20..=36).step_by(4).any(|offset| field(memory, offset) == 0) {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let subject = field(memory, 4);
            let Some(guid) = guid_at(memory, subject) else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            let dll = field(memory, 8);
            let dll = read_text(memory, dll, true);
            for (offset, function) in SIP_FUNCTIONS {
                let name = field(memory, offset);
                if name == 0 {
                    continue;
                }
                let key = format!("{OID_KEY}\\EncodingType 0\\{function}\\{guid}");
                registry::set_string(&key, "Dll", dll.as_bytes());
                registry::set_string(&key, "FuncName", read_text(memory, name, true).as_bytes());
            }
            done
        }
        "CryptSIPRemoveProvider" => {
            let Some(guid) = (args[0] != 0).then(|| guid_at(memory, args[0])).flatten() else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            for (_, function) in SIP_FUNCTIONS {
                registry::delete_key(&format!("{OID_KEY}\\EncodingType 0\\{function}\\{guid}"));
            }
            done
        }
        // (name, flags): a set's handle.
        "CryptInitOIDFunctionSet" => Some(ApiOutcome::new(crate::win32::nt6::alloc(ctx, 16), count)),
        // (module, encoding, function name, count, functions, flags).
        "CryptInstallOIDFunctionAddress" | "CryptFreeOIDFunctionAddress" => done,
        // (&action GUID, flags, CRYPT_REGISTER_ACTIONID*): eight
        // CRYPT_TRUST_REG_ENTRY { cbStruct, DLL, function } after cbStruct.
        "WintrustAddActionID" => {
            let size = memory.read_u32(args[2]).unwrap_or(0);
            if args[0] == 0 || args[2] == 0 || size < 4 + 12 * PROVIDERS.len() as u32 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let Some(guid) = guid_at(memory, args[0]) else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            for (index, provider) in PROVIDERS.iter().enumerate() {
                let entry = args[2] + 4 + 12 * index as u32;
                let dll = memory.read_u32(entry + 4).unwrap_or(0);
                let function = memory.read_u32(entry + 8).unwrap_or(0);
                if dll == 0 || function == 0 {
                    continue;
                }
                let key = format!("{TRUST_KEY}\\{provider}\\{guid}");
                registry::set_string(&key, "$DLL", read_text(memory, dll, true).as_bytes());
                registry::set_string(&key, "$Function", read_text(memory, function, true).as_bytes());
            }
            done
        }
        "WintrustRemoveActionID" => {
            let Some(guid) = (args[0] != 0).then(|| guid_at(memory, args[0])).flatten() else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            for provider in PROVIDERS {
                registry::delete_key(&format!("{TRUST_KEY}\\{provider}\\{guid}"));
            }
            done
        }
        // (usage OID, CRYPT_PROVIDER_REGDEFUSAGE { cbStruct, &action GUID,
        // DLL (UTF-16), allocation callback, free callback (ANSI) }).
        "WintrustAddDefaultForUsage" => {
            let field = |memory: &mut dyn GuestMemory, i: u32| memory.read_u32(args[1] + 4 * i).unwrap_or(0);
            if args[0] == 0 || args[1] == 0 || field(memory, 0) < 20 || field(memory, 1) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let action = field(memory, 1);
            let Some(guid) = guid_at(memory, action) else {
                return fail(ERROR_INVALID_PARAMETER);
            };
            let key = format!("{TRUST_KEY}\\Usages\\{}", read_text(memory, args[0], false));
            let dll = field(memory, 2);
            if dll != 0 {
                registry::set_string(&key, "$DLL", read_text(memory, dll, true).as_bytes());
            }
            for (index, value) in [(3, "CallbackAllocFunction"), (4, "CallbackFreeFunction")] {
                let function = field(memory, index);
                if function != 0 {
                    registry::set_string(&key, value, read_text(memory, function, false).as_bytes());
                }
            }
            registry::set_string(&key, "DefaultId", guid.as_bytes());
            done
        }
        // (&flags): the user's, or the defaults, written then.
        "WintrustGetRegPolicyFlags" => {
            let flags = match registry::query(POLICY_KEY, "State") {
                Some((_, data)) if data.len() >= 4 => u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
                _ => {
                    registry::set(POLICY_KEY, "State", REG_DWORD, &DEFAULT_POLICY.to_le_bytes());
                    DEFAULT_POLICY
                }
            };
            if args[0] != 0 {
                let _ = memory.write_u32(args[0], flags);
            }
            Some(ApiOutcome::new(0, count))
        }
        "WintrustSetRegPolicyFlags" => {
            registry::set(POLICY_KEY, "State", REG_DWORD, &args[0].to_le_bytes());
            done
        }
        _ => None,
    }
}

const REG_DWORD: u32 = 4;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::win32::nt6::testing::{call32, wide, x86};
    use crate::win32::{registry, GuestMemory};

    #[test]
    fn oid_functions_are_registered_and_unregistered() {
        // CRYPTDLG.DLL's DllRegisterServer (IE5, #388): through the 32-bit
        // system call interface, as GetProcAddress hands it out.
        let (ctx, mut m) = x86();
        m.write_bytes(0x100, b"CryptDllEncodeObject\0").unwrap();
        // An OID string: above 0xFFFF (below, it is a number).
        m.write_bytes(0x2_0000, b"1.3.6.1.4.1.311.16.1.1.388\0").unwrap();
        m.write_bytes(0x300, &wide("cryptdlg.dll")).unwrap();
        m.write_bytes(0x400, b"EncodeAttrSequence\0").unwrap();
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptRegisterOIDFunction", &[1, 0x100, 0x2_0000, 0x300, 0x400]), 1);
        let key = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Cryptography\\OID\\EncodingType 1\\CryptDllEncodeObject\\1.3.6.1.4.1.311.16.1.1.388";
        assert_eq!(registry::query(key, "Dll").unwrap().1, b"cryptdlg.dll");
        assert_eq!(registry::query(key, "FuncName").unwrap().1, b"EncodeAttrSequence");
        // A numeric OID; the encoding's message half is not in the name.
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptRegisterOIDFunction", &[0x0001_0001, 0x100, 38_801, 0x300, 0]), 1);
        let numbered = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Cryptography\\OID\\EncodingType 1\\CryptDllEncodeObject\\#38801";
        assert!(registry::key_exists(numbered));
        assert!(registry::query(numbered, "FuncName").is_none());
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptUnregisterOIDFunction", &[1, 0x100, 0x2_0000]), 1);
        assert!(!registry::key_exists(key));
        registry::delete_key(numbered);
        // No DLL: nothing done, success; no OID: E_INVALIDARG.
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptRegisterOIDFunction", &[1, 0x100, 0x2_0000, 0, 0]), 1);
        assert!(!registry::key_exists(key));
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptRegisterOIDFunction", &[1, 0x100, 0, 0x300, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, super::E_INVALIDARG);
    }

    #[test]
    fn subject_interface_packages_and_default_dlls_are_registered() {
        // What IE5's RunOnceEx registrations call next (#388).
        let (ctx, mut m) = x86();
        // {C689AAB8-8E78-11D0-8C47-00C04FC295EE}
        let guid = [0xB8, 0xAA, 0x89, 0xC6, 0x78, 0x8E, 0xD0, 0x11, 0x8C, 0x47, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE];
        m.write_bytes(0x100, &guid).unwrap();
        m.write_bytes(0x200, &wide("WINTRUST.DLL")).unwrap();
        let names = ["CryptSIPGetSignedDataMsg", "CryptSIPPutSignedDataMsg", "CryptSIPCreateIndirectData", "CryptSIPVerifyIndirectData", "CryptSIPRemoveSignedDataMsg"];
        m.write_u32(0x1000, 48).unwrap();
        m.write_u32(0x1004, 0x100).unwrap();
        m.write_u32(0x1008, 0x200).unwrap();
        for (i, name) in names.iter().enumerate() {
            let at = 0x400 + 0x80 * i as u32;
            m.write_bytes(at, &wide(name)).unwrap();
            m.write_u32(0x1014 + 4 * i as u32, at).unwrap();
        }
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptSIPAddProvider", &[0x1000]), 1);
        let base = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Cryptography\\OID\\EncodingType 0";
        let get = format!("{base}\\CryptSIPDllGetSignedDataMsg\\{{C689AAB8-8E78-11D0-8C47-00C04FC295EE}}");
        assert_eq!(registry::query(&get, "Dll").unwrap().1, b"WINTRUST.DLL");
        assert_eq!(registry::query(&get, "FuncName").unwrap().1, b"CryptSIPGetSignedDataMsg");
        assert!(!registry::key_exists(&format!("{base}\\CryptSIPDllIsMyFileType\\{{C689AAB8-8E78-11D0-8C47-00C04FC295EE}}")));
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptSIPRemoveProvider", &[0x100]), 1);
        assert!(!registry::key_exists(&get));
        // Without a required function: ERROR_INVALID_PARAMETER.
        m.write_u32(0x1018, 0).unwrap();
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptSIPAddProvider", &[0x1000]), 0);

        // Default DLLs: a list, kept in order, each once.
        m.write_bytes(0x3000, b"CertDllVerifyRevocation388\0").unwrap();
        m.write_bytes(0x3100, &wide("cryptnet.dll")).unwrap();
        m.write_bytes(0x3200, &wide("first.dll")).unwrap();
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptRegisterDefaultOIDFunction", &[0, 0x3000, u32::MAX, 0x3100]), 1);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptRegisterDefaultOIDFunction", &[0, 0x3000, 0, 0x3200]), 1);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptRegisterDefaultOIDFunction", &[0, 0x3000, 0, 0x3200]), 0);
        let key = format!("{base}\\CertDllVerifyRevocation388\\DEFAULT");
        assert_eq!(super::dll_list(&key), ["first.dll", "cryptnet.dll"]);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptUnregisterDefaultOIDFunction", &[0, 0x3000, 0x3200]), 1);
        assert_eq!(super::dll_list(&key), ["cryptnet.dll"]);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptUnregisterDefaultOIDFunction", &[0, 0x3000, 0x3200]), 0);
        registry::delete_key(&key);
        // A DLL's own OID functions: a set, installed.
        assert_ne!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptInitOIDFunctionSet", &[0x3000, 0]), 0);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CryptInstallOIDFunctionAddress", &[0, 1, 0x3000, 0, 0, 0]), 1);
    }

    #[test]
    fn policy_flags_default_and_persist() {
        // INITPKI's DllInstall (IE5, #388).
        let (ctx, mut m) = x86();
        registry::delete_value(super::POLICY_KEY, "State");
        assert_eq!(call32(&ctx, &mut m, "WINTRUST.dll", "WintrustGetRegPolicyFlags", &[0x100]), 0);
        assert_eq!(m.read_u32(0x100), Some(super::DEFAULT_POLICY));
        assert_eq!(call32(&ctx, &mut m, "WINTRUST.dll", "WintrustSetRegPolicyFlags", &[0x23C]), 1);
        call32(&ctx, &mut m, "WINTRUST.dll", "WintrustGetRegPolicyFlags", &[0x100]);
        assert_eq!(m.read_u32(0x100), Some(0x23C));
        registry::delete_value(super::POLICY_KEY, "State");
    }

    #[test]
    fn trust_actions_register_their_providers() {
        let (ctx, mut m) = x86();
        // {A692C1C0-388D-11D1-8C88-00AA00686F13}
        let guid = [0xC0, 0xC1, 0x92, 0xA6, 0x8D, 0x38, 0xD1, 0x11, 0x8C, 0x88, 0x00, 0xAA, 0x00, 0x68, 0x6F, 0x13];
        m.write_bytes(0x100, &guid).unwrap();
        m.write_bytes(0x300, &wide("CRYPTDLG.dll")).unwrap();
        m.write_bytes(0x340, &wide("CertTrustInit")).unwrap();
        m.write_bytes(0x380, &wide("CertTrustFinalPolicy")).unwrap();
        // CRYPT_REGISTER_ACTIONID: Initialization and FinalPolicy only.
        m.write_u32(0x200, 0x64).unwrap();
        for (index, dll, function) in [(0u32, 0x300, 0x340), (5, 0x300, 0x380)] {
            let entry = 0x204 + 12 * index;
            m.write_u32(entry, 12).unwrap();
            m.write_u32(entry + 4, dll).unwrap();
            m.write_u32(entry + 8, function).unwrap();
        }
        assert_eq!(call32(&ctx, &mut m, "WINTRUST.dll", "WintrustAddActionID", &[0x100, 0, 0x200]), 1);
        let base = "HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Cryptography\\Providers\\Trust";
        let id = "{A692C1C0-388D-11D1-8C88-00AA00686F13}";
        let init = format!("{base}\\Initialization\\{id}");
        assert_eq!(registry::query(&init, "$DLL").unwrap().1, b"CRYPTDLG.dll");
        assert_eq!(registry::query(&init, "$Function").unwrap().1, b"CertTrustInit");
        assert_eq!(registry::query(&format!("{base}\\FinalPolicy\\{id}"), "$Function").unwrap().1, b"CertTrustFinalPolicy");
        assert!(!registry::key_exists(&format!("{base}\\Message\\{id}")), "an empty entry is left out");
        assert_eq!(call32(&ctx, &mut m, "WINTRUST.dll", "WintrustRemoveActionID", &[0x100]), 1);
        assert!(!registry::key_exists(&init));
        // The default action of a usage (SOFTPUB's DllRegisterServer).
        m.write_bytes(0x500, b"1.3.6.1.5.5.7.3.3\0").unwrap();
        m.write_bytes(0x540, b"SoftpubLoadDefUsageCallData\0").unwrap();
        for (i, value) in [20u32, 0x100, 0x300, 0x540, 0].iter().enumerate() {
            m.write_u32(0x600 + 4 * i as u32, *value).unwrap();
        }
        assert_eq!(call32(&ctx, &mut m, "WINTRUST.dll", "WintrustAddDefaultForUsage", &[0x500, 0x600]), 1);
        let usage = format!("{base}\\Usages\\1.3.6.1.5.5.7.3.3");
        assert_eq!(registry::query(&usage, "DefaultId").unwrap().1, id.as_bytes());
        assert_eq!(registry::query(&usage, "CallbackAllocFunction").unwrap().1, b"SoftpubLoadDefUsageCallData");
        assert!(registry::query(&usage, "CallbackFreeFunction").is_none());
        registry::delete_key(&usage);
        // A structure too small: ERROR_INVALID_PARAMETER.
        m.write_u32(0x200, 8).unwrap();
        assert_eq!(call32(&ctx, &mut m, "WINTRUST.dll", "WintrustAddActionID", &[0x100, 0, 0x200]), 0);
        assert_eq!(ctx.shared.borrow().last_error, super::ERROR_INVALID_PARAMETER);
    }
}
