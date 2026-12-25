//! Tests of the API sets' measured hosts (#2138): Windows' matching rule,
//! each set reaching the DLL Windows hosts it in, by GetProcAddress and by
//! an import, in 32- and 64-bit processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::api_set_hosts::MEASURED;
use super::{api_set_host, GuestMemory};
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

/// A process (64- or 32-bit) whose dynamic thunks start at 0x7000_0000.
fn process(x64: bool) -> (crate::win32::ApiContext, Sparse) {
    let (mut ctx, _) = crate::win32::nt6::testing::x64();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    (ctx, Sparse::new(if x64 { 8 } else { 4 }))
}

/// KERNEL32!`function`(`text`, `then`...) of a 32- or 64-bit process.
fn kernel32(ctx: &crate::win32::ApiContext, memory: &mut Sparse, function: &str, text: &str, then: &[u32]) -> u32 {
    let _ = memory.write_bytes(0x10400, &[text.as_bytes(), b"\0"].concat());
    let args: Vec<u32> = then.iter().copied().chain([0x10400]).collect();
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(function.into()), &args, 0).unwrap().value
}

/// The sets of the measured map (`native_api_sets.txt`, Windows Server
/// 2025, #2129) whose host is a DLL OTW serves, with OTW's name of it.
fn served_rows() -> Vec<(&'static str, &'static str)> {
    let kept = include_str!("native_api_sets.txt");
    kept.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(set, host)| {
            // Windows Storage's functions (the shell namespace's) OTW has
            // as SHELL32's (`HOST_AS` of the generator).
            if host == "windows.storage.dll" {
                return Some((set, "SHELL32.dll"));
            }
            let handle = crate::win32::kernel32::system_module_handle(host)?;
            let ours = api_set_host(host).or_else(|| crate::win32::kernel32::system_module_name(handle))?;
            Some((set, ours))
        })
        .collect()
}

#[test]
fn an_api_set_is_matched_as_windows_matches_it() {
    // (`apiset2129.c`, run 51753617944: the map has -l1-1-3.)
    for set in [
        "ext-ms-win-uxtheme-themes-l1-1-0.dll",
        "ext-ms-win-uxtheme-themes-l1-1-3.dll",
        "ext-ms-win-uxtheme-themes-l1-1-9.dll",
        "EXT-MS-WIN-UXTHEME-THEMES-L1-1-0.DLL",
        "ext-ms-win-uxtheme-themes-l1-1-0",
    ] {
        assert_eq!(api_set_host(set), Some("UxTheme.dll"), "{set}");
    }
    // Another set, and a name without a version: not the measured one
    // (Windows finds neither; OTW's prefix rule answers as before).
    for set in ["ext-ms-win-uxtheme-themes-l1-2-0.dll", "ext-ms-win-uxtheme-themes-l2-1-0.dll", "ext-ms-win-uxtheme-themes.dll"] {
        assert_eq!(api_set_host(set), Some("KERNEL32.dll"), "{set}");
    }
    // Not an API set at all.
    assert_eq!(api_set_host("uxtheme.dll"), None);
    assert_eq!(api_set_host("ext-ms"), None);
}

#[test]
fn the_measured_table_is_sorted_and_names_dlls_otw_has() {
    assert!(MEASURED.windows(2).all(|pair| pair[0].0 < pair[1].0), "sorted, each set once");
    for (set, host) in MEASURED {
        assert_eq!(*set, set.to_ascii_lowercase());
        assert!(!set.ends_with(".dll") && set.starts_with(|c: char| c == 'a' || c == 'e'), "{set}");
        let handle = crate::win32::kernel32::system_module_handle(host);
        assert!(handle.is_some(), "{set}: {host} is a DLL OTW serves");
        // OTW's own spelling of it (KERNELBASE's functions are KERNEL32's).
        assert!(handle.and_then(crate::win32::kernel32::system_module_name) == Some(*host) || *host == "KERNEL32.dll", "{host}");
    }
}

#[test]
fn every_set_whose_host_otw_serves_resolves_to_that_dll() {
    // The kept rows of the measured map (no protected host): each set
    // whose Windows host is a DLL OTW serves goes to that DLL.
    let rows = served_rows();
    assert!(rows.len() > 100, "{}", rows.len());
    for (set, host) in rows {
        let ours = api_set_host(set).unwrap_or("none");
        assert!(ours.eq_ignore_ascii_case(host), "{set}: Windows {host}, OTW {ours}");
        assert!(crate::win32::kernel32::system_module_handle(ours).is_some(), "{set}: {ours}");
    }
}

#[test]
fn sets_of_kernelbase_and_ntdll_keep_the_dlls_otw_has_their_functions_in() {
    // Windows hosts these in KERNELBASE or ntdll (run 51753617944); OTW
    // has their functions as ADVAPI32's, VERSION's, SHLWAPI's, USER32's
    // and KERNEL32's (RegOpenKeyExW is not KERNEL32's in OTW).
    for (set, ours) in [
        ("api-ms-win-core-registry-l1-1-0.dll", "ADVAPI32.dll"),
        ("api-ms-win-security-base-l1-2-0.dll", "ADVAPI32.dll"),
        ("api-ms-win-eventing-provider-l1-1-0.dll", "ADVAPI32.dll"),
        ("api-ms-win-core-version-l1-1-0.dll", "VERSION.dll"),
        ("api-ms-win-downlevel-shlwapi-l1-1-0.dll", "SHLWAPI.dll"),
        ("api-ms-win-downlevel-user32-l1-1-0.dll", "USER32.dll"),
        ("api-ms-win-core-rtlsupport-l1-1-0.dll", "KERNEL32.dll"),
        ("api-ms-win-core-synch-l1-2-0.dll", "KERNEL32.dll"),
    ] {
        assert_eq!(api_set_host(set), Some(ours), "{set}");
    }
    // Sets of the other protected DLLs the rules gave wrong: GDI32's and
    // ADVAPI32's own (measured hosts gdi32.dll, advapi32.dll).
    for (set, ours) in [
        ("ext-ms-win-rtcore-gdi-rgn-l1-1-0.dll", "GDI32.dll"),
        ("api-ms-win-dx-d3dkmt-l1-1-0.dll", "GDI32.dll"),
        ("ext-ms-win-advapi32-registry-l1-1-0.dll", "ADVAPI32.dll"),
        ("api-ms-win-core-shutdown-l1-1-0.dll", "ADVAPI32.dll"),
    ] {
        assert_eq!(api_set_host(set), Some(ours), "{set}");
    }
}

/// A set of each newly right host and a function of it: (set, host,
/// function). (GDI+'s set: the gdiplus crate's `tests/api_set.rs`, where
/// its functions are.)
const MOVED: &[(&str, &str, &str)] = &[
    ("ext-ms-win-uxtheme-themes-l1-1-0.dll", "UxTheme.dll", "OpenThemeData"),
    ("ext-ms-win-shell-comctl32-init-l1-1-0.dll", "COMCTL32.dll", "InitCommonControlsEx"),
    ("ext-ms-win-shell-shlwapi-l1-1-0.dll", "SHLWAPI.dll", "PathFileExistsW"),
    ("api-ms-win-shcore-scaling-l1-1-1.dll", "SHCORE.dll", "GetDpiForMonitor"),
    ("ext-ms-win-rtcore-gdi-object-l1-1-0.dll", "GDI32.dll", "GetStockObject"),
    ("ext-ms-win-com-ole32-l1-1-0.dll", "OLE32.dll", "CoCreateInstance"),
];

#[test]
fn gdipluss_set_is_gdiplus() {
    assert_eq!(api_set_host("ext-ms-win-gdi-gdiplus-l1-1-0.dll"), Some("gdiplus.dll"));
    assert_eq!(api_set_host("ext-ms-win-gdi-gdiplus-l1-1-7.dll"), Some("gdiplus.dll"));
}

#[test]
fn a_set_loads_as_its_host_and_get_proc_address_gives_the_hosts_function() {
    for x64 in [false, true] {
        for (set, host, function) in MOVED {
            assert_eq!(api_set_host(set), Some(*host), "{set}");
            let (ctx, mut memory) = process(x64);
            let module = kernel32(&ctx, &mut memory, "LoadLibraryA", set, &[]);
            assert_ne!(module, 0, "{set} (x64 {x64})");
            assert_eq!(module, kernel32(&ctx, &mut memory, "LoadLibraryA", host, &[]), "{set} is {host} (x64 {x64})");
            let address = kernel32(&ctx, &mut memory, "GetProcAddress", function, &[module]);
            assert_ne!(address, 0, "{host}!{function} (x64 {x64})");
            // The thunk is the host's function.
            let shared = ctx.shared.borrow();
            let at = shared.dynamic_imports.iter().position(|(_, name)| name == function).expect("a dynamic thunk");
            assert!(shared.dynamic_imports[at].0.eq_ignore_ascii_case(host), "{:?} (x64 {x64})", shared.dynamic_imports[at]);
        }
    }
}

#[test]
fn an_import_through_a_set_binds_as_the_hosts_function() {
    let (ctx, _) = process(true);
    for (set, host, function) in MOVED {
        let name = ImportName::ByName((*function).into());
        // 32-bit: the import is served when the host's function is.
        assert!(crate::win32::arg_count(host, &name).is_some(), "{host}!{function}");
        assert_eq!(crate::win32::arg_count(set, &name), crate::win32::arg_count(host, &name), "{set}!{function}");
        // 64-bit.
        assert!(crate::win32::x64::arg_count(&ctx, host, &name).is_some(), "{host}!{function} (x64)");
        assert_eq!(crate::win32::x64::arg_count(&ctx, set, &name), crate::win32::x64::arg_count(&ctx, host, &name), "{set}!{function} (x64)");
    }
}
