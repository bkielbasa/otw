//! What OTW's file of a system DLL exports (#2406): the list, the export
//! directory made of it as a program walking the file reads it, and what
//! Windows' own files have (`testdata/xmap2406-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::{PeImage, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386};

const WINDOWS: &str = include_str!("testdata/xmap2406-windows.txt");

/// What Windows printed for `label`.
pub(crate) fn windows(label: &str) -> &'static str {
    WINDOWS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| line.strip_prefix(label).and_then(|rest| rest.strip_prefix(": ")))
        .unwrap_or_else(|| panic!("no line {label:?} in xmap2406-windows.txt"))
}

fn file_of(dll: &str, machine: u16) -> Vec<u8> {
    crate::win32::system_files::image(dll, machine, &[0; 0x5C], &of_machine(dll, machine), &[])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn text_at(bytes: &[u8], at: usize) -> &str {
    let end = bytes[at..].iter().position(|&b| b == 0).unwrap();
    ::std::str::from_utf8(&bytes[at..at + end]).unwrap()
}

/// The export directory of a file as the probe reads it, by hand: its
/// line of numbers as `xmap2406.c` prints it, and each name with its
/// forwarder or the bytes of its code.
fn walked(bytes: &[u8]) -> (String, Vec<(String, Result<Vec<u8>, String>)>) {
    let pe = PeImage::parse(bytes.to_vec()).expect("a PE");
    let at = |rva: u32| pe.rva_to_offset(rva).unwrap_or_else(|| panic!("rva {rva:#x} is in no section"));
    let directories = u32_at(bytes, 0x3C) as usize + 24 + if pe.is64 { 112 } else { 96 };
    let (rva, size) = (u32_at(bytes, directories), u32_at(bytes, directories + 4));
    let dir = at(rva);
    let (base, functions, names) = (u32_at(bytes, dir + 16), u32_at(bytes, dir + 20) as usize, u32_at(bytes, dir + 24) as usize);
    let (function_table, name_table, ordinal_table) = (at(u32_at(bytes, dir + 28)), at(u32_at(bytes, dir + 32)), at(u32_at(bytes, dir + 36)));
    let section = |rva: u32| pe.sections.iter().position(|s| rva >= s.virtual_address && rva < s.virtual_address + s.virtual_size).unwrap();
    let flags = |index: usize| u32_at(bytes, u32_at(bytes, 0x3C) as usize + 24 + if pe.is64 { 0xF0 } else { 0xE0 } + 40 * index + 36);
    let (mut forwarders, mut empty, mut executable, mut addresses) = (0, 0, 0, Vec::new());
    for index in 0..functions {
        match u32_at(bytes, function_table + 4 * index) {
            0 => empty += 1,
            address if address >= rva && address < rva + size => forwarders += 1,
            address => {
                executable += usize::from(flags(section(address)) & 0x2000_0000 != 0);
                addresses.push(address);
            }
        }
    }
    let kept = addresses.len();
    addresses.sort_unstable();
    addresses.dedup();
    let mut found = Vec::new();
    for index in 0..names {
        let name = text_at(bytes, at(u32_at(bytes, name_table + 4 * index)));
        let function = u16::from_le_bytes(bytes[ordinal_table + 2 * index..ordinal_table + 2 * index + 2].try_into().unwrap()) as usize;
        let address = u32_at(bytes, function_table + 4 * function);
        let what = if address >= rva && address < rva + size {
            Err(text_at(bytes, at(address)).to_owned())
        } else {
            Ok(bytes[at(address)..at(address) + STUB as usize].to_vec())
        };
        found.push((name.to_owned(), what));
    }
    let sorted = found.windows(2).all(|pair| pair[0].0 < pair[1].0);
    let in_section = section(rva);
    let line = format!(
        "name \"{}\"; flags 0x{:X}; base {base}; functions {functions}; names {names}; forwarders {forwarders}; empty {empty}; addresses {kept} distinct {} in executable sections {executable}; names sorted {}; directory in \"{}\" section characteristics 0x{:08X}",
        text_at(bytes, at(u32_at(bytes, dir + 12))),
        u32_at(bytes, dir),
        addresses.len(),
        u8::from(sorted),
        pe.sections[in_section].name_string(),
        flags(in_section),
    );
    (line, found)
}

/// The `; `-separated part of a line that starts with `key`, without it.
fn part<'a>(line: &'a str, key: &str) -> &'a str {
    line.split("; ").find_map(|part| part.strip_prefix(key).and_then(|rest| rest.strip_prefix(' '))).unwrap_or_else(|| panic!("no {key} in {line:?}"))
}

#[test]
fn the_list_has_the_dlls_otw_provides_and_the_functions_it_implements() {
    let dlls: Vec<&str> = dlls().collect();
    assert!(dlls.len() > 100, "{} DLLs", dlls.len());
    for dll in &dlls {
        assert_eq!(*dll, dll.to_ascii_lowercase(), "lower case");
        assert!(crate::win32::dlls::builtin_dll(dll), "{dll} is a DLL OTW provides");
        assert!(in_windows(dll) && in_windows(&dll.to_ascii_uppercase()));
    }
    assert!(!in_windows("nosuch2406.dll"));
    assert!(of("nosuch2406.dll").is_empty());
    // By name, with the ordinal; by ordinal (WS2_32's are the same in
    // every Windows).
    let kernel32 = of("kernel32.dll");
    assert!(kernel32.len() > 500, "{} of KERNEL32's", kernel32.len());
    assert!(kernel32.iter().any(|e| e.name == Some("CreateFileW") && e.forward.is_none()));
    assert!(of("ws2_32.dll").contains(&Export { ordinal: 1, name: Some("accept"), forward: None }));
    assert!(of("NTDLL.DLL").iter().any(|e| e.name == Some("NtClose")));
    // No two exports of a DLL have one ordinal.
    for dll in dlls {
        let mut ordinals: Vec<u16> = of(dll).iter().map(|e| e.ordinal).collect();
        let all = ordinals.len();
        ordinals.sort_unstable();
        ordinals.dedup();
        assert_eq!(ordinals.len(), all, "{dll}");
    }
}

#[test]
fn a_function_that_is_ntdlls_on_windows_is_a_forwarder_to_it() {
    for (dll, name) in [
        ("kernel32.dll", "AddVectoredExceptionHandler"),
        ("kernel32.dll", "RemoveVectoredExceptionHandler"),
        ("kernel32.dll", "AddVectoredContinueHandler"),
        ("kernel32.dll", "RemoveVectoredContinueHandler"),
        ("kernel32.dll", "HeapAlloc"),
        ("kernelbase.dll", "HeapAlloc"),
        ("kernelbase.dll", "HeapFree"),
    ] {
        let said = windows(&format!("{dll}!{name}"));
        let target = said.strip_prefix("forwarder \"").and_then(|rest| rest.strip_suffix('"')).unwrap_or_else(|| panic!("{dll}!{name}: {said}"));
        let export = of(dll).into_iter().find(|e| e.name == Some(name)).unwrap_or_else(|| panic!("{dll}!{name} is not exported"));
        assert_eq!(export.forward, Some(target), "{dll}!{name}");
        // (The function it names is one OTW's NTDLL exports.)
        let function = target.rsplit('.').next().unwrap();
        assert!(of("ntdll.dll").iter().any(|e| e.name == Some(function)), "{target}");
    }
    // What Windows has as code is code here.
    for (dll, name) in [("kernel32.dll", "HeapFree"), ("kernel32.dll", "CreateFileW"), ("kernel32.dll", "GetLastError"), ("ntdll.dll", "NtClose"), ("version.dll", "GetFileVersionInfoW")] {
        assert!(windows(&format!("{dll}!{name}")).starts_with("code"));
        let export = of(dll).into_iter().find(|e| e.name == Some(name)).unwrap_or_else(|| panic!("{dll}!{name} is not exported"));
        assert_eq!(export.forward, None, "{dll}!{name}");
    }
    // A forwarder to a function OTW's NTDLL has not stays the DLL's own.
    for export in dlls().flat_map(of) {
        if let Some(target) = export.forward {
            let function = target.rsplit('.').next().unwrap();
            assert!(of("ntdll.dll").iter().any(|e| e.name == Some(function)), "{target}");
        }
    }
}

#[test]
fn a_program_walking_the_file_finds_each_export_as_in_windows_files() {
    for (dll, machine) in [("kernel32.dll", IMAGE_FILE_MACHINE_AMD64), ("ntdll.dll", IMAGE_FILE_MACHINE_AMD64), ("version.dll", IMAGE_FILE_MACHINE_I386), ("user32.dll", IMAGE_FILE_MACHINE_ARM64), ("ws2_32.dll", IMAGE_FILE_MACHINE_I386)] {
        let bytes = file_of(dll, machine);
        let (line, found) = walked(&bytes);
        let exports = of_machine(dll, machine);
        // What does not depend on how many functions a DLL has is what
        // Windows' file has: no flags, the names sorted, the directory in
        // a read-only data section named .rdata.
        if dll != "ws2_32.dll" {
            let said = windows(&format!("{dll} exports"));
            for key in ["flags", "names sorted", "directory in"] {
                assert_eq!(part(&line, key), part(said, key), "{dll}: {key}");
            }
            assert!(part(&line, "name").eq_ignore_ascii_case(part(said, "name")), "{dll}: {line}");
        }
        // Every function OTW implements is found under its name, each
        // with code of its own in an executable section.
        let named = exports.iter().filter(|e| e.name.is_some()).count();
        let forwarded = exports.iter().filter(|e| e.forward.is_some()).count();
        assert_eq!(found.len(), named, "{dll}: {line}");
        assert_eq!(part(&line, "names"), named.to_string());
        assert_eq!(part(&line, "forwarders"), forwarded.to_string());
        let code = exports.len() - forwarded;
        assert_eq!(part(&line, "addresses"), format!("{code} distinct {code} in executable sections {code}"), "{dll}");
        let mut stubs: Vec<&Vec<u8>> = found.iter().filter_map(|(_, what)| what.as_ref().ok()).collect();
        let all = stubs.len();
        stubs.sort_unstable();
        stubs.dedup();
        assert_eq!(stubs.len(), all, "{dll}: no two exports have the same code");
        for export in &exports {
            let Some(name) = export.name else { continue };
            let (_, what) = found.iter().find(|(known, _)| known == name).unwrap_or_else(|| panic!("{dll}!{name}"));
            assert_eq!(what.as_ref().err().map(String::as_str), export.forward, "{dll}!{name}");
        }
        // The loader's own parser reads the same: by name and by ordinal.
        let pe = PeImage::parse(bytes).expect("a PE");
        let directory = pe.export_directory.as_ref().expect("exports");
        assert_eq!(directory.names.len(), named, "{dll}");
        assert_eq!(directory.forwarders.len(), forwarded, "{dll}");
        for export in &exports {
            let address = directory.rva_for_ordinal(export.ordinal).unwrap_or_else(|| panic!("{dll}#{}", export.ordinal));
            if let Some(name) = export.name {
                assert_eq!(directory.rva_for_name(name), Some(address), "{dll}!{name}");
            }
        }
    }
    // A DLL OTW has no function of exports nothing, and is a DLL still.
    let (line, found) = walked(&file_of("xmllite.dll", IMAGE_FILE_MACHINE_AMD64));
    assert!(of("xmllite.dll").is_empty() && found.is_empty());
    assert_eq!(part(&line, "functions"), "0");
    assert_eq!(part(&line, "name"), "\"xmllite.dll\"");
}

#[test]
fn the_pe32_file_has_the_32_bit_dlls_ordinals_and_functions() {
    // (scripts/api-inventory/exports/x64 and x86, #2421.)
    let ordinal = |exports: &[Export], name: &str| exports.iter().find(|e| e.name == Some(name)).map(|e| e.ordinal);
    let (wide, narrow) = (of("ntdll.dll"), of_machine("ntdll.dll", IMAGE_FILE_MACHINE_I386));
    assert_eq!((ordinal(&wide, "NtUnmapViewOfSection"), ordinal(&narrow, "NtUnmapViewOfSection")), (Some(673), Some(684)));
    assert_eq!(of_machine("ntdll.dll", IMAGE_FILE_MACHINE_AMD64), wide);
    assert_eq!(of_machine("ntdll.dll", IMAGE_FILE_MACHINE_ARM64), wide);
    // A function only the 32-bit DLL has, and the ordinals no two share.
    let (wide, narrow) = (of("kernel32.dll"), of_machine("kernel32.dll", IMAGE_FILE_MACHINE_I386));
    assert_eq!((ordinal(&wide, "InterlockedIncrement"), ordinal(&narrow, "InterlockedIncrement")), (None, Some(926)));
    for dll in dlls() {
        let exports = of_machine(dll, IMAGE_FILE_MACHINE_I386);
        let mut ordinals: Vec<u16> = exports.iter().map(|e| e.ordinal).collect();
        assert!(ordinals.windows(2).all(|pair| pair[0] < pair[1]), "{dll}: sorted, each once");
        ordinals.dedup();
        assert_eq!(ordinals.len(), exports.len(), "{dll}");
    }
    // By ordinal alone, the same in both.
    assert!(of_machine("ws2_32.dll", IMAGE_FILE_MACHINE_I386).contains(&Export { ordinal: 1, name: Some("accept"), forward: None }));
}

#[test]
fn a_system_services_code_is_the_stub_a_program_reads_its_number_from() {
    // x86-64: mov r10, rcx; mov eax, n; syscall; ret.
    assert_eq!(stub(IMAGE_FILE_MACHINE_AMD64, Some((0x2A, 0, 0)), 7)[..11], [0x4C, 0x8B, 0xD1, 0xB8, 0x2A, 0, 0, 0, 0x0F, 0x05, 0xC3]);
    // x86 (WOW64's): mov eax, n; mov edx, routine; call edx; ret 4n.
    assert_eq!(stub(IMAGE_FILE_MACHINE_I386, Some((0x2A, 8, 0x1000_1000)), 7)[..15], [0xB8, 0x2A, 0, 0, 0, 0xBA, 0, 0x10, 0, 0x10, 0xFF, 0xD2, 0xC2, 8, 0]);
    // Any other: mov eax, ordinal; ret (ARM64: mov w0, #ordinal; ret).
    assert_eq!(stub(IMAGE_FILE_MACHINE_AMD64, None, 0x1234)[..7], [0xB8, 0x34, 0x12, 0, 0, 0xC3, 0xCC]);
    assert_eq!(stub(IMAGE_FILE_MACHINE_ARM64, None, 3)[..8], [0x60, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]);
    // In NTDLL's file a service has the number it has in the process
    // (`services`), in both kinds of file; a function that is none has
    // no system call.
    let services = ["NtAllocateVirtualMemory", "NtClose", "NtCreateFile"];
    for machine in [IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_I386] {
        let bytes = crate::win32::system_files::image("ntdll.dll", machine, &[0; 0x5C], &of_machine("ntdll.dll", machine), &services);
        let (_, found) = walked(&bytes);
        let code = |name: &str| found.iter().find(|(known, _)| known == name).and_then(|(_, what)| what.clone().ok()).unwrap_or_else(|| panic!("{name}"));
        let number = |code: &[u8]| if machine == IMAGE_FILE_MACHINE_AMD64 { u32_at(code, 4) } else { u32_at(code, 1) };
        assert_eq!(number(&code("NtClose")), 1);
        assert_eq!(number(&code("NtCreateFile")), 2);
        if machine == IMAGE_FILE_MACHINE_AMD64 {
            assert_eq!(code("NtClose")[..4], [0x4C, 0x8B, 0xD1, 0xB8]);
            assert_eq!(code("NtClose")[8..11], [0x0F, 0x05, 0xC3]);
        } else {
            assert_eq!((code("NtClose")[0], code("NtClose")[5], &code("NtClose")[10..13]), (0xB8, 0xBA, &[0xFF, 0xD2, 0xC2][..]));
            // (NtClose(handle): ret 4.)
            assert_eq!(code("NtClose")[13..15], [4, 0]);
        }
        // (One the process has no number for: a number no service has.)
        assert!(number(&code("NtQueryObject")) >= 0x1000);
        assert_eq!(code("RtlAllocateHeap")[0], 0xB8);
        assert_eq!(code("RtlAllocateHeap")[5], 0xC3);
    }
}
