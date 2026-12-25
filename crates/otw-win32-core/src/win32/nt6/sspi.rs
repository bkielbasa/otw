//! SECUR32's Security Support Provider Interface: the dispatch table
//! programs fetch at start-up (`InitSecurityInterface`) and the functions
//! in it. OTW has no security packages (Schannel, Kerberos, NTLM): the
//! table is there, listing none, and asking for credentials or a context
//! fails as Windows does for a package it lacks, so a program reports
//! that it cannot make a TLS connection instead of stopping.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{kernel32, ApiContext, GuestMemory, GuestMemoryAt};

const SEC_E_OK: u64 = 0;
const SEC_E_INVALID_HANDLE: u64 = 0x8009_0301;
const SEC_E_UNSUPPORTED_FUNCTION: u64 = 0x8009_0302;
const SEC_E_SECPKG_NOT_FOUND: u64 = 0x8009_0305;
/// SECURITY_SUPPORT_PROVIDER_INTERFACE_VERSION_4.
const VERSION: u32 = 4;

/// The table's entries in order (`SecurityFunctionTableA/W`), `None` for
/// its reserved ones. Names end in A or W as the table's kind asks.
const TABLE: [Option<&str>; 31] = [
    Some("EnumerateSecurityPackages*"),
    Some("QueryCredentialsAttributes*"),
    Some("AcquireCredentialsHandle*"),
    Some("FreeCredentialsHandle"),
    None,
    Some("InitializeSecurityContext*"),
    Some("AcceptSecurityContext"),
    Some("CompleteAuthToken"),
    Some("DeleteSecurityContext"),
    Some("ApplyControlToken"),
    Some("QueryContextAttributes*"),
    Some("ImpersonateSecurityContext"),
    Some("RevertSecurityContext"),
    Some("MakeSignature"),
    Some("VerifySignature"),
    Some("FreeContextBuffer"),
    Some("QuerySecurityPackageInfo*"),
    None,
    None,
    Some("ExportSecurityContext"),
    Some("ImportSecurityContext*"),
    Some("AddCredentials*"),
    None,
    Some("QuerySecurityContextToken"),
    Some("EncryptMessage"),
    Some("DecryptMessage"),
    Some("SetContextAttributes*"),
    Some("SetCredentialsAttributes*"),
    Some("ChangeAccountPassword*"),
    Some("QueryContextAttributesEx*"),
    Some("QueryCredentialsAttributesEx*"),
];

pub fn arg_count(name: &str) -> Option<usize> {
    let base = name.strip_suffix(['A', 'W']).filter(|&base| base == "InitSecurityInterface" || TABLE.iter().flatten().any(|e| e.strip_suffix('*') == Some(base)));
    Some(match base.unwrap_or(name) {
        "InitSecurityInterface" => 0,
        "FreeCredentialsHandle" | "DeleteSecurityContext" | "FreeContextBuffer" | "ImpersonateSecurityContext"
        | "RevertSecurityContext" => 1,
        "EnumerateSecurityPackages" | "ApplyControlToken" | "CompleteAuthToken" | "QuerySecurityPackageInfo"
        | "QuerySecurityContextToken" => 2,
        "QueryCredentialsAttributes" | "QueryContextAttributes" => 3,
        "MakeSignature" | "VerifySignature" | "EncryptMessage" | "DecryptMessage" | "ExportSecurityContext"
        | "ImportSecurityContext" | "SetContextAttributes" | "SetCredentialsAttributes" | "QueryContextAttributesEx"
        | "QueryCredentialsAttributesEx" => 4,
        "ChangeAccountPassword" => 8,
        "AcquireCredentialsHandle" => 9,
        "AddCredentials" => 8,
        "AcceptSecurityContext" => 9,
        "InitializeSecurityContext" => 12,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    Some(match name {
        "InitSecurityInterfaceA" | "InitSecurityInterfaceW" => table(ctx, memory, name.ends_with('W')).map_or(0, u64::from),
        // No packages; a 64-bit program's outs whole (#2157).
        "EnumerateSecurityPackagesA" | "EnumerateSecurityPackagesW" => {
            if a[0] != 0 {
                let _ = memory.write_u32_at(a[0], 0);
            }
            if a[1] != 0 {
                let _ = memory.write_ptr_at(a[1], 0);
            }
            SEC_E_OK
        }
        "QuerySecurityPackageInfoA" | "QuerySecurityPackageInfoW" | "AcquireCredentialsHandleA"
        | "AcquireCredentialsHandleW" | "AddCredentialsA" | "AddCredentialsW" => SEC_E_SECPKG_NOT_FOUND,
        // Buffers the packages handed out: there are none.
        "FreeContextBuffer" => SEC_E_OK,
        // No credentials or contexts were made.
        "FreeCredentialsHandle" | "DeleteSecurityContext" | "InitializeSecurityContextA" | "InitializeSecurityContextW"
        | "AcceptSecurityContext" | "QueryContextAttributesA" | "QueryContextAttributesW" | "EncryptMessage"
        | "DecryptMessage" | "ApplyControlToken" | "CompleteAuthToken" | "MakeSignature" | "VerifySignature"
        | "ImpersonateSecurityContext" | "RevertSecurityContext" | "QuerySecurityContextToken"
        | "ExportSecurityContext" | "QueryCredentialsAttributesA" | "QueryCredentialsAttributesW" => SEC_E_INVALID_HANDLE,
        _ => SEC_E_UNSUPPORTED_FUNCTION,
    })
}

/// The dispatch table (made once per kind): its version, then a pointer
/// to each function.
fn table(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool) -> Option<u32> {
    let size = memory.ptr_size();
    let names = entries(wide);
    let block = ctx.shared.borrow_mut().heap.alloc(size * (names.len() as u32 + 1))?;
    let _ = memory.write_ptr(block, VERSION as u64);
    for (index, name) in names.iter().enumerate() {
        let address = name.as_deref().and_then(|name| kernel32::import_thunk(ctx, "secur32.dll", name)).unwrap_or(0);
        let _ = memory.write_ptr(block + size * (index as u32 + 1), address as u64);
    }
    Some(block)
}

/// The table's function names for its kind.
fn entries(wide: bool) -> Vec<Option<String>> {
    let suffix = if wide { "W" } else { "A" };
    TABLE.iter().map(|entry| entry.map(|name| match name.strip_suffix('*') {
        Some(base) => format!("{base}{suffix}"),
        None => name.to_string(),
    })).collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn every_entry_of_the_table_is_a_function_here() {
        for wide in [false, true] {
            let names = entries(wide);
            assert_eq!(names[2].as_deref(), Some(if wide { "AcquireCredentialsHandleW" } else { "AcquireCredentialsHandleA" }));
            assert_eq!(names[15].as_deref(), Some("FreeContextBuffer"));
            for name in names.iter().flatten() {
                assert!(arg_count(name).is_some(), "{name}");
            }
        }
        assert_eq!(arg_count("InitSecurityInterfaceA"), Some(0));
        assert_eq!(arg_count("InitializeSecurityContextW"), Some(12));
    }

    #[test]
    fn there_are_no_packages() {
        let ctx = ApiContext::default();
        struct Unmapped;
        impl GuestMemory for Unmapped {
            fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
                None
            }
            fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
                None
            }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
                None
            }
        }
        let args = [0u64; 12];
        assert_eq!(call(&ctx, &mut Unmapped, "AcquireCredentialsHandleW", &args), Some(SEC_E_SECPKG_NOT_FOUND));
        assert_eq!(call(&ctx, &mut Unmapped, "DeleteSecurityContext", &args), Some(SEC_E_INVALID_HANDLE));
        assert_eq!(call(&ctx, &mut Unmapped, "FreeContextBuffer", &args), Some(SEC_E_OK));
    }
}
