//! LoadLibraryEx as a data file (#2420, `datafile`) against what Windows
//! printed (`testdata/datafile2420-windows.txt`, the probe
//! `scripts/windows-oracle/datafile2420.c`): the handle's low bits and
//! the view, the resource calls, the module calls and FreeLibrary for
//! such a handle, files that are no PE, names, a module that is loaded
//! and a DLL OTW provides. In a 64-bit process and a 32-bit one, which
//! Windows answered alike.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::collections::BTreeMap;

// What #2420 left (#2451), with this file's DLL.
#[path = "datafile2451_tests.rs"]
mod leftovers;

use super::{after, number, part, Proc, BUFFER, ME, OUT, UNTOUCHED};
use crate::kernel::memory::GuestMemory;
use crate::win32::system_exports::Export;

const WINDOWS: &str = include_str!("testdata/datafile2420-windows.txt");

/// Where the tests keep a second string, and a program's image.
const NAME: u32 = 0x11_0000;
const PROGRAM: u32 = 0x12_0000;

/// What Windows printed for `label`.
fn windows(label: &str) -> &'static str {
    WINDOWS
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| line.strip_prefix(label).and_then(|rest| rest.strip_prefix(": ")))
        .unwrap_or_else(|| panic!("no line {label:?} in datafile2420-windows.txt"))
}

/// A part `… VALUE err ERROR …` of a line: the value and the error.
fn answer(text: &str) -> (u64, u64) {
    let words: Vec<&str> = text.split(' ').collect();
    let at = words.iter().position(|word| *word == "err").unwrap_or_else(|| panic!("no err in {text:?}"));
    (number(words[at - 1]), number(words[at + 1]))
}

/// A call's answer as a line has it: whether it is not 0, and the last
/// error ([`UNTOUCHED`] where Windows left it).
fn seen((value, error): (u64, u32)) -> (u64, u64) {
    (u64::from(value != 0), u64::from(error))
}

/// A resource's type or name: a string sorts before a number, as in a
/// resource directory.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Name(&'static str),
    Id(u32),
}

/// A resource section for the image address `rva`: each (type, name)
/// with its bytes, in US English.
fn resource_section(rva: u32, list: &[(Key, Key, Vec<u8>)]) -> Vec<u8> {
    let mut types: BTreeMap<Key, BTreeMap<Key, &[u8]>> = BTreeMap::new();
    for (kind, name, data) in list {
        types.entry(kind.clone()).or_default().insert(name.clone(), data);
    }
    let count: usize = types.values().map(BTreeMap::len).sum();
    let type_dirs = 16 + 8 * types.len();
    let name_dirs = type_dirs + types.values().map(|names| 16 + 8 * names.len()).sum::<usize>();
    let entries = name_dirs + count * 24;
    let strings = entries + count * 16;
    let mut out = vec![0u8; strings];
    let mut tail: Vec<u8> = Vec::new();
    fn put32(out: &mut [u8], at: usize, value: u32) {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    // A directory's counts of named and numbered entries.
    fn header(out: &mut [u8], at: usize, keys: &mut dyn Iterator<Item = &Key>) {
        let (mut named, mut ids) = (0u16, 0u16);
        for key in keys {
            match key {
                Key::Name(_) => named += 1,
                Key::Id(_) => ids += 1,
            }
        }
        out[at + 12..at + 14].copy_from_slice(&named.to_le_bytes());
        out[at + 14..at + 16].copy_from_slice(&ids.to_le_bytes());
    }
    let key = |tail: &mut Vec<u8>, key: &Key| match key {
        Key::Id(id) => *id,
        Key::Name(name) => {
            let at = strings + tail.len();
            tail.extend_from_slice(&(name.len() as u16).to_le_bytes());
            tail.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            0x8000_0000 | at as u32
        }
    };
    header(&mut out, 0, &mut types.keys());
    let (mut type_at, mut name_at, mut entry_at) = (type_dirs, name_dirs, entries);
    for (index, (kind, names)) in types.iter().enumerate() {
        let id = key(&mut tail, kind);
        put32(&mut out, 16 + index * 8, id);
        put32(&mut out, 20 + index * 8, 0x8000_0000 | type_at as u32);
        header(&mut out, type_at, &mut names.keys());
        for (index, (name, data)) in names.iter().enumerate() {
            let id = key(&mut tail, name);
            put32(&mut out, type_at + 16 + index * 8, id);
            put32(&mut out, type_at + 20 + index * 8, 0x8000_0000 | name_at as u32);
            out[name_at + 14] = 1;
            put32(&mut out, name_at + 16, 0x409);
            put32(&mut out, name_at + 20, entry_at as u32);
            tail.resize(tail.len().next_multiple_of(4), 0);
            put32(&mut out, entry_at, rva + (strings + tail.len()) as u32);
            put32(&mut out, entry_at + 4, data.len() as u32);
            tail.extend_from_slice(data);
            name_at += 24;
            entry_at += 16;
        }
        type_at += 16 + 8 * names.len();
    }
    out.extend_from_slice(&tail);
    out
}

/// An RT_STRING block: sixteen strings, each its length and its UTF-16.
fn string_block(strings: &[(usize, &str)]) -> Vec<u8> {
    let mut block = Vec::new();
    for index in 0..16 {
        let text = strings.iter().find(|(at, _)| *at == index).map_or("", |(_, text)| text);
        block.extend_from_slice(&(text.len() as u16).to_le_bytes());
        block.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    }
    block
}

/// The probe's message table: messages 1 and 2, UTF-16.
fn message_table() -> Vec<u8> {
    let mut table = Vec::new();
    for value in [1u32, 1, 2, 16] {
        table.extend_from_slice(&value.to_le_bytes());
    }
    for text in ["first\r\n\0", "second %1\r\n\0"] {
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        table.extend_from_slice(&(units.len() as u16 + 4).to_le_bytes());
        table.extend_from_slice(&1u16.to_le_bytes());
        table.extend_from_slice(&units);
    }
    table
}

/// A DLL as the probe's (`datafile2420dll.c` with its resources, but
/// for the icon, the bitmap, the menu and the dialog): one export, and
/// the string table, the RCDATA, the message table and a version
/// block. OTW's own image of a DLL (`system_files::image`) without its
/// mark, its resource section replaced: `machine`'s, x86-64 or x86.
fn probe_dll(machine: u16) -> Vec<u8> {
    let exports = [Export { ordinal: 1, name: Some("otw_probe_2420"), forward: None }];
    let mut bytes = crate::win32::system_files::image("probe2420.dll", machine, &[0; 0x5C], &exports, &[]);
    bytes[0x40..0x54].fill(0);
    let u32_at = |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let u16_at = |bytes: &[u8], at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let pe = u32_at(&bytes, 0x3C) as usize;
    let optional = pe + 24;
    let directories = optional + if u16_at(&bytes, optional) == 0x20B { 112 } else { 96 };
    // (The resources are the last section.)
    let section = optional + u16_at(&bytes, pe + 20) as usize + (u16_at(&bytes, pe + 6) as usize - 1) * 40;
    let (rva, raw) = (u32_at(&bytes, section + 12), u32_at(&bytes, section + 20) as usize);
    let resources = resource_section(
        rva,
        &[
            (Key::Id(10), Key::Id(7), b"OTW-2420-RCDATA\0".to_vec()),
            (Key::Id(10), Key::Name("NAMED"), b"abcd".to_vec()),
            (Key::Id(10), Key::Id(9), b"nine".to_vec()),
            (Key::Id(6), Key::Id(1), string_block(&[(1, "one"), (2, "second")])),
            (Key::Id(6), Key::Id(2), string_block(&[(1, "seventeen")])),
            (Key::Id(6), Key::Id(257), string_block(&[(0, "four thousand")])),
            (Key::Id(11), Key::Id(1), message_table()),
            (Key::Id(16), Key::Id(1), vec![0; 0x5C]),
        ],
    );
    bytes.truncate(raw);
    bytes.extend_from_slice(&resources);
    bytes.resize(bytes.len().next_multiple_of(0x200), 0);
    let put = |bytes: &mut [u8], at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let length = resources.len() as u32;
    put(&mut bytes, section + 8, length);
    put(&mut bytes, section + 16, length.next_multiple_of(0x200));
    put(&mut bytes, directories + 20, length);
    put(&mut bytes, optional + 56, rva + length.next_multiple_of(0x1000));
    bytes
}

fn machine(wide: bool) -> u16 {
    if wide { 0x8664 } else { 0x014C }
}

/// The file `guest` (`C:\…`) on the test's drive, with `bytes`.
fn file(guest: &str, bytes: &[u8]) {
    let host = crate::win32::crt::drive_root().join(guest[3..].replace('\\', "/"));
    ::std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    ::std::fs::write(host, bytes).unwrap();
}

/// `text` at `at` in the process's memory.
fn put(p: &mut Proc, at: u32, text: &str) -> u64 {
    p.m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
    u64::from(at)
}

fn load(p: &mut Proc, path: &str, flags: u64) -> (u64, u32) {
    let text = p.text(path);
    p.call("kernel32.dll", "LoadLibraryExA", &[text, 0, flags])
}

fn free(p: &mut Proc, handle: u64) -> (u64, u32) {
    p.call("kernel32.dll", "FreeLibrary", &[handle])
}

/// VirtualQuery at `at`: the region's size, state, protection and type.
fn query(p: &mut Proc, at: u64) -> (u64, u32, u32, u32) {
    if p.wide {
        return p.query(ME, at);
    }
    p.m.write_bytes(BUFFER, &[0; 28]).unwrap();
    assert_eq!(p.k32("VirtualQuery", &[at, u64::from(BUFFER), 28]), 28);
    let field = |p: &mut Proc, index: u32| p.m.read_u32(BUFFER + index * 4).unwrap();
    (u64::from(field(p, 3)), field(p, 4), field(p, 5), field(p, 6))
}

/// LoadLibraryEx's answer against the start of Windows' line: whether
/// it loaded, the last error and the handle's low bits.
fn same_load(label: &str, said: &str, (handle, error): (u64, u32)) {
    assert_eq!(u64::from(handle != 0), after(said, "loaded"), "{label}: {said}");
    assert_eq!(u64::from(error), after(said, "err"), "{label}: the last error, {said}");
    assert_eq!(handle & 3, number(part(said, "low bits").unwrap()), "{label}: {said}");
}

/// FindResourceA of `name` and `kind` (a number, or a string) in
/// `module`: the HRSRC and the last error.
fn find(p: &mut Proc, module: u64, name: Key, kind: Key) -> (u64, u32) {
    let name = match name {
        Key::Id(id) => u64::from(id),
        Key::Name(text) => put(p, NAME, text),
    };
    let kind = match kind {
        Key::Id(id) => u64::from(id),
        Key::Name(text) => put(p, NAME + 0x40, text),
    };
    p.call("kernel32.dll", "FindResourceA", &[module, name, kind])
}

/// Both kinds of process, each with a drive of its own.
fn both(name: &str, mut test: impl FnMut(&mut Proc)) {
    for wide in [true, false] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("{name}-{}", if wide { 64 } else { 32 }));
        let mut p = Proc::new(wide);
        test(&mut p);
        p.end();
    }
}

#[test]
fn a_data_files_handle_has_windows_low_bits_and_its_view_is_the_files_bytes_or_the_image() {
    both("datafile2420-handle", |p| {
        let targets = [
            ("dll", "C:\\probe2420.dll", machine(p.wide), &[0x2u64, 0x20, 0x40, 0x22, 0x60, 0x42, 0x62, 0x3][..]),
            ("other width dll", "C:\\other2420.dll", machine(!p.wide), &[0x0, 0x2, 0x20, 0x40, 0x1][..]),
            ("exe", "C:\\probe2420.exe", machine(p.wide), &[0x2, 0x20][..]),
            ("other width exe", "C:\\other2420.exe", machine(!p.wide), &[0x2][..]),
            ("dll named .dat", "C:\\probe2420.dat", machine(p.wide), &[0x2][..]),
            ("dll with no extension", "C:\\probe2420", machine(p.wide), &[0x2][..]),
        ];
        for (target, path, machine, flags) in targets {
            let bytes = probe_dll(machine);
            file(path, &bytes);
            for &flags in flags {
                let label = format!("{target} flags {flags:#X}");
                let (handle, error) = load(p, path, flags);
                same_load(&label, windows(&label), (handle, error));
                if handle == 0 {
                    continue;
                }
                let base = handle & !3;
                if let Some(said) = WINDOWS.lines().find_map(|line| line.strip_prefix(&format!("{label} view: "))) {
                    let (region, state, protect, kind) = query(p, base);
                    assert_eq!((u64::from(kind), u64::from(protect), u64::from(state)), (after(said, "type"), after(said, "prot"), after(said, "state")), "{label}: {said}");
                    if number(part(said, "is the file's size up to a page").unwrap()) == 1 {
                        assert_eq!(region, bytes.len().next_multiple_of(0x1000) as u64, "{label}: the view is the file's size");
                        assert_eq!(p.m.read_bytes(base as u32, 0x200).unwrap(), bytes[..0x200], "{label}: the file's bytes");
                    }
                    assert_eq!(p.m.read_bytes(base as u32, 2).unwrap(), b"MZ", "{label}: {said}");
                }
                assert_eq!(free(p, handle).0, 1, "{label}");
            }
        }
    });
}

#[test]
fn the_resource_calls_answer_for_a_data_files_handle_as_on_windows() {
    both("datafile2420-resources", |p| {
        file("C:\\probe2420.dll", &probe_dll(machine(p.wide)));
        for flags in [0x2u64, 0x20] {
            let (handle, _) = load(p, "C:\\probe2420.dll", flags);
            let base = handle & !3;
            let inside = |at: u64| at >= base && at < base + 0x1_0000;
            let label = format!("dll flags {flags:#X}");
            let said = windows(&format!("{label} resources"));
            let asked = [
                ("rcdata 7", Key::Id(7), Key::Id(10)),
                ("rcdata NAMED", Key::Name("NAMED"), Key::Id(10)),
                ("rcdata \"named\"", Key::Name("named"), Key::Id(10)),
                ("rcdata \"#7\"", Key::Name("#7"), Key::Id(10)),
                ("type \"#10\" 7", Key::Id(7), Key::Name("#10")),
                ("rcdata 8", Key::Id(8), Key::Id(10)),
                ("type 77", Key::Id(7), Key::Id(77)),
                ("string block 1", Key::Id(1), Key::Id(6)),
            ];
            for (what, name, kind) in asked {
                let line = part(said, what).unwrap();
                let (found, error) = find(p, handle, name, kind);
                assert_eq!(u64::from(found != 0), number(line), "{label} {what}: {line}");
                if found == 0 {
                    assert_eq!(u64::from(error), after(line, "err"), "{label} {what}: {line}");
                    continue;
                }
                assert_eq!(p.k32("SizeofResource", &[handle, found]), after(line, "size"), "{label} {what}: {line}");
                let loaded = p.k32("LoadResource", &[handle, found]);
                assert_eq!(u64::from(loaded != 0), after(line, "loaded"), "{label} {what}: {line}");
                let bytes = p.k32("LockResource", &[loaded]);
                assert!(inside(bytes), "{label} {what}: the bytes are in the view, {line}");
                if what == "rcdata 7" {
                    assert_eq!(p.m.read_bytes(bytes as u32, 15).unwrap(), b"OTW-2420-RCDATA", "{label}: {line}");
                }
            }
            // Strings.
            let said = windows(&format!("{label} strings"));
            for id in [1u64, 2, 17, 4096, 3, 99] {
                let line = part(said, &format!("LoadStringW {id}")).unwrap();
                let length = p.call("user32.dll", "LoadStringW", &[handle, id, u64::from(BUFFER), 64]).0;
                assert_eq!(length, after(line, "->"), "{label}: LoadStringW {id} {line}");
            }
            let line = part(said, "LoadStringW 17 by pointer").unwrap();
            assert_eq!(p.call("user32.dll", "LoadStringW", &[handle, 17, u64::from(OUT), 0]).0, after(line, "->"), "{label}: {line}");
            let text = p.word(OUT);
            assert!(inside(text), "{label}: the text is in the view, {line}");
            let units: Vec<u8> = "seventeen".encode_utf16().flat_map(u16::to_le_bytes).collect();
            assert_eq!(p.m.read_bytes(text as u32, units.len()).unwrap(), units, "{label}: {line}");
            let line = part(said, "LoadStringA 2").unwrap();
            assert_eq!(p.call("user32.dll", "LoadStringA", &[handle, 2, u64::from(BUFFER), 64]).0, after(line, "->"), "{label}: {line}");
            assert_eq!(p.m.read_bytes(BUFFER, 7).unwrap(), b"second\0", "{label}: {line}");
            let line = part(said, "LoadStringW 17 in 4").unwrap();
            assert_eq!(p.call("user32.dll", "LoadStringW", &[handle, 17, u64::from(BUFFER), 4]).0, after(line, "->"), "{label}: {line}");
            // FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS.
            let line = part(said, "FormatMessage 1").unwrap();
            assert_eq!(p.k32("FormatMessageW", &[0x800 | 0x200, handle, 1, 0, u64::from(BUFFER), 64, 0]), after(line, "->"), "{label}: {line}");
            // The view's address without the handle's bit: an image's
            // answers, a view of the file's bytes is no image.
            let said = windows(&format!("{label} without the bits"));
            let (found, error) = find(p, base, Key::Id(7), Key::Id(10));
            let line = part(said, "FindResource").unwrap();
            assert_eq!(u64::from(found != 0), number(line), "{label}: without the bits, {said}");
            if found == 0 {
                assert_eq!(u64::from(error), after(line, "err"), "{label}: without the bits, {said}");
            }
            let line = part(said, "LoadString").unwrap();
            assert_eq!(p.call("user32.dll", "LoadStringW", &[base, 1, u64::from(BUFFER), 64]).0, number(line), "{label}: without the bits, {said}");
            assert_eq!(free(p, handle).0, 1);
        }
        // The A call's lines.
        for flags in [0x2u64, 0x20, 0x40] {
            let label = format!("LoadLibraryExA flags {flags:#X}");
            let said = windows(&label);
            let (handle, error) = load(p, "C:\\probe2420.dll", flags);
            same_load(&label, said, (handle, error));
            assert_eq!(u64::from(find(p, handle, Key::Id(7), Key::Id(10)).0 != 0), number(part(said, "FindResourceA").unwrap()), "{label}: {said}");
            assert_eq!(p.call("user32.dll", "LoadStringA", &[handle, 1, u64::from(BUFFER), 32]).0, number(part(said, "LoadStringA").unwrap()), "{label}: {said}");
            assert_eq!(seen(free(p, handle)), answer(part(said, "FreeLibrary").unwrap()), "{label}: {said}");
        }
    });
}

#[test]
fn the_module_calls_do_not_know_a_data_files_handle_and_free_library_unmaps_it_once() {
    both("datafile2420-module", |p| {
        let path = "C:\\probe2420.dll";
        file(path, &probe_dll(machine(p.wide)));
        for flags in [0x2u64, 0x20] {
            let label = format!("dll flags {flags:#X}");
            let (handle, _) = load(p, path, flags);
            let base = handle & !3;
            let said = windows(&format!("{label} module"));
            let parts: Vec<&str> = said.split("; ").collect();
            let function = put(p, NAME, "otw_probe_2420");
            let name = put(p, NAME + 0x40, "probe2420.dll");
            let whole = put(p, NAME + 0x80, path);
            let (out, buffer) = (u64::from(OUT), u64::from(BUFFER));
            let calls: [(&str, &[u64]); 11] = [
                ("GetProcAddress", &[handle, function]),
                ("GetProcAddress", &[handle, 1]),
                ("GetProcAddress", &[base, function]),
                ("GetModuleHandleA", &[name]),
                ("GetModuleHandleA", &[whole]),
                ("GetModuleHandleExA", &[0, whole, out]),
                // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | _UNCHANGED_REFCOUNT.
                ("GetModuleHandleExA", &[6, base + 0x40, out]),
                ("GetModuleHandleExA", &[6, handle, out]),
                ("GetModuleFileNameA", &[handle, buffer, 260]),
                ("GetModuleFileNameA", &[base, buffer, 260]),
                ("DisableThreadLibraryCalls", &[handle]),
            ];
            assert_eq!(parts.len(), calls.len(), "{said}");
            for ((function, args), said) in calls.into_iter().zip(parts) {
                assert_eq!(seen(p.call("kernel32.dll", function, args)), answer(said), "{label}: {function}, {said}");
            }
            // Loaded again: a view of its own.
            let said = windows(&format!("{label} free"));
            let parts: Vec<&str> = said.split("; ").collect();
            let (second, error) = load(p, path, flags);
            assert_eq!((u64::from(second != 0), u64::from(error)), (after(parts[0], "again"), after(parts[0], "err")), "{label}: {}", parts[0]);
            assert_eq!(u64::from(second == handle), after(parts[0], "handle"), "{label}: {}", parts[0]);
            assert_eq!(second & 3, after(parts[0], "bits"), "{label}: {}", parts[0]);
            assert_eq!(seen(free(p, second)), (after(parts[0], "freed"), u64::from(UNTOUCHED)), "{label}: {}", parts[0]);
            // Freed: unmapped; freed again; freed without the bits.
            assert_eq!(seen(free(p, handle)), answer(parts[4]), "{label}: {}", parts[4]);
            assert_eq!(u64::from(query(p, base).1), after(parts[4], "after"), "{label}: {}", parts[4]);
            assert_eq!(seen(free(p, handle)), answer(parts[5]), "{label}: {}", parts[5]);
            let (third, _) = load(p, path, flags);
            assert_eq!(seen(free(p, third & !3)), answer(parts[6]), "{label}: {}", parts[6]);
            assert_eq!(u64::from(query(p, third & !3).1), after(parts[6], "after"), "{label}: {}", parts[6]);
            assert_eq!(free(p, third).0, 1, "{label}");
        }
        // A file handle given with a data file flag.
        let label = "dll flags 0x2 with a file handle of 4";
        let text = p.text(path);
        same_load(label, windows(label), p.call("kernel32.dll", "LoadLibraryExA", &[text, 4, 0x2]));
    });
}

#[test]
fn a_file_is_open_while_it_is_loaded_as_a_data_file_and_shared_as_on_windows() {
    both("datafile2420-sharing", |p| {
        let path = "C:\\probe2420.dll";
        file(path, &probe_dll(machine(p.wide)));
        for flags in [0x2u64, 0x40] {
            let label = format!("dll flags {flags:#X} file meanwhile");
            let said = windows(&label);
            let parts: Vec<&str> = said.split("; ").collect();
            let (handle, _) = load(p, path, flags);
            assert_ne!(handle, 0, "{label}");
            // (Access, share mode): GENERIC_READ shared with all, with
            // readers, with none; GENERIC_WRITE and DELETE shared with all.
            for (index, (access, share)) in [(0x8000_0000u64, 7u64), (0x8000_0000, 1), (0x8000_0000, 0), (0x4000_0000, 7), (0x1_0000, 7)].into_iter().enumerate() {
                let text = p.text(path);
                let (opened, error) = p.call("kernel32.dll", "CreateFileA", &[text, access, share, 0, 3, 0, 0]);
                let there = opened as u32 != u32::MAX;
                assert_eq!(u64::from(there), answer(parts[index]).0, "{label}: {}", parts[index]);
                if there {
                    assert_eq!(p.k32("CloseHandle", &[opened]), 1);
                } else {
                    assert_eq!(u64::from(error), answer(parts[index]).1, "{label}: {}", parts[index]);
                }
            }
            assert_eq!(free(p, handle).0, 1, "{label}");
            // Freed: the file is closed.
            let text = p.text(path);
            let opened = p.k32("CreateFileA", &[text, 0xC000_0000, 0, 0, 3, 0, 0]);
            assert_ne!(opened as u32, u32::MAX, "{label}: opened for itself alone once it is freed");
            assert_eq!(p.k32("CloseHandle", &[opened]), 1);
        }
    });
}

#[test]
fn a_file_that_is_no_pe_or_not_there_fails_as_on_windows() {
    both("datafile2420-odd", |p| {
        let mut stub = vec![0u8; 0x200];
        stub[..2].copy_from_slice(b"MZ");
        stub[0x3C] = 0x80;
        let mut far = stub.clone();
        far[0x3C..0x40].copy_from_slice(&0x1_0000u32.to_le_bytes());
        let mut marked = stub.clone();
        marked[0x80..0x82].copy_from_slice(b"PE");
        file("C:\\odd\\text.dll", b"this is no program\r\n");
        file("C:\\odd\\empty.dll", b"");
        file("C:\\odd\\one.dll", b"M");
        file("C:\\odd\\mz.dll", &stub);
        file("C:\\odd\\mzfar.dll", &far);
        file("C:\\odd\\mzpe.dll", &marked);
        let cases: [(&str, &str, &[u64]); 8] = [
            ("a text file", "C:\\odd\\text.dll", &[0x2, 0x20, 0x40]),
            ("an empty file", "C:\\odd\\empty.dll", &[0x2, 0x20, 0x40]),
            ("a file of one byte", "C:\\odd\\one.dll", &[0x2, 0x20]),
            ("MZ without PE", "C:\\odd\\mz.dll", &[0x2, 0x20]),
            ("MZ with a header past the end", "C:\\odd\\mzfar.dll", &[0x2]),
            ("MZ and PE and zeros", "C:\\odd\\mzpe.dll", &[0x2, 0x20]),
            ("a file that is not there", "C:\\odd\\nosuch.dll", &[0x0, 0x2, 0x20]),
            ("a folder", "C:\\odd\\.", &[0x2]),
        ];
        for (what, path, flags) in cases {
            for &flags in flags {
                let label = format!("{what} flags {flags:#X}");
                let said = windows(&label);
                let (handle, error) = load(p, path, flags);
                same_load(&label, said, (handle, error));
                if handle != 0 {
                    // (No resources in it.)
                    assert_eq!(seen(find(p, handle, Key::Id(7), Key::Id(10))), answer(part(said, "FindResource rcdata 7").unwrap()), "{label}: {said}");
                    assert_eq!(seen(free(p, handle)), answer(part(said, "FreeLibrary").unwrap()), "{label}: {said}");
                }
            }
        }
    });
}

/// A line of a name's load (`light_case` of the probe) against OTW:
/// the handle, the view's kind, whether GetModuleHandle of the name
/// answers the handle, an RCDATA and the version resource, FreeLibrary.
fn same_name(p: &mut Proc, label: &str, name: &str, flags: u64) {
    let said = windows(label);
    let (handle, error) = load(p, name, flags);
    same_load(label, said, (handle, error));
    if handle == 0 {
        return;
    }
    let text = p.text(name);
    assert_eq!(u64::from(p.k32("GetModuleHandleA", &[text]) == handle), number(part(said, "is the module of that name").unwrap()), "{label}: {said}");
    if handle & 3 != 0 {
        let (_, _, protect, kind) = query(p, handle & !3);
        assert_eq!((u64::from(kind), u64::from(protect)), (number(part(said, "type").unwrap()), after(said, "prot")), "{label}: {said}");
        assert_eq!(seen(find(p, handle, Key::Id(7), Key::Id(10))), answer(part(said, "FindResource rcdata 7").unwrap()), "{label}: {said}");
        assert_eq!(u64::from(find(p, handle, Key::Id(1), Key::Id(16)).0 != 0), number(part(said, "version").unwrap()), "{label}: the version resource, {said}");
    }
    assert_eq!(seen(free(p, handle)), answer(part(said, "FreeLibrary").unwrap()), "{label}: {said}");
}

#[test]
fn a_name_is_searched_for_and_a_dll_otw_provides_is_its_module_or_its_file() {
    both("datafile2420-names", |p| {
        // The program: in C:\app, its image importing USER32.
        p.ctx.shared.borrow_mut().program_path = b"C:\\app\\app.exe".to_vec();
        let mut image = vec![0u8; 0x400];
        image[..2].copy_from_slice(b"MZ");
        image[0x3C] = 0x80;
        image[0x80..0x84].copy_from_slice(b"PE\0\0");
        image[0x98..0x9A].copy_from_slice(&(if p.wide { 0x20Bu16 } else { 0x10B }).to_le_bytes());
        let directories = 0x98 + if p.wide { 112 } else { 96 };
        image[directories + 8..directories + 12].copy_from_slice(&0x200u32.to_le_bytes());
        image[0x20C..0x210].copy_from_slice(&0x280u32.to_le_bytes());
        image[0x280..0x28B].copy_from_slice(b"USER32.dll\0");
        p.m.write_bytes(PROGRAM, &image).unwrap();
        p.ctx.image_base = PROGRAM;
        file("C:\\app\\named2420.dll", &probe_dll(machine(p.wide)));
        let other = if p.wide { "C:\\Windows\\SysWOW64\\version.dll" } else { "C:\\Windows\\Sysnative\\version.dll" };
        let cases: [(&str, &str, &[u64]); 13] = [
            ("named2420.dll (the program's folder)", "named2420.dll", &[0x2]),
            ("named2420", "named2420", &[0x2, 0x20]),
            ("nosuch2420.dll", "nosuch2420.dll", &[0x2]),
            ("an empty name", "", &[0x2]),
            // Loaded in every process, and what the program imports.
            ("kernel32.dll", "kernel32.dll", &[0x2, 0x20, 0x40]),
            ("kernel32", "kernel32", &[0x2]),
            ("ntdll.dll", "ntdll.dll", &[0x2]),
            ("user32.dll", "user32.dll", &[0x2]),
            // Not loaded: OTW's file of it.
            ("version.dll", "version.dll", &[0x2, 0x20]),
            ("version", "version", &[0x2]),
            ("version.", "version.", &[0x2]),
            ("the other width's version.dll by its path", other, &[0x2, 0x20]),
            ("a file that is not there", "C:\\app\\nosuch.dll", &[0x2]),
        ];
        for (what, name, flags) in cases {
            // (A 32-bit process's way to the 64-bit folder is not OTW's.)
            if name.contains("Sysnative") {
                continue;
            }
            for &flags in flags {
                same_name(p, &format!("{what} flags {flags:#X}"), name, flags);
            }
        }
        // SHELL32, which the program does not import: its file, with
        // the version resource.
        let said = windows("system shell32.dll flags 0x2").split_once("; ").unwrap().1;
        let (handle, error) = load(p, "C:\\Windows\\System32\\shell32.dll", 0x2);
        same_load("system shell32.dll", said, (handle, error));
        assert_eq!(u64::from(find(p, handle, Key::Id(1), Key::Id(16)).0 != 0), number(part(said, "version 1").unwrap()), "{said}");
        assert_eq!(seen(free(p, handle)), answer(part(said, "FreeLibrary").unwrap()), "{said}");
    });
}

#[test]
fn a_module_that_is_loaded_is_the_answer_itself_and_a_file_of_its_name_elsewhere_a_view() {
    both("datafile2420-held", |p| {
        file("C:\\w\\twin\\held.dll", &probe_dll(machine(p.wide)));
        let held = 0x6000_0000u64;
        p.ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "held.dll".into(), image_base: held as u32, size: 0x3000, path: b"C:\\w\\held.dll".to_vec(), ..Default::default() });
        for flags in [0x2u64, 0x20, 0x40, 0x62] {
            let label = format!("held flags {flags:#X} by its path");
            let said = windows(&label);
            let (by_path, rest) = said.split_once("; by its name: ").unwrap();
            let (by_name, twin) = rest.split_once("; a file of the same name in another folder: ").unwrap();
            for (said, name) in [(by_path, "C:\\w\\held.dll"), (by_name, "held.dll"), (twin, "C:\\w\\twin\\held.dll")] {
                let (handle, error) = load(p, name, flags);
                same_load(&label, said, (handle, error));
                assert_eq!(u64::from(handle == held), number(part(said, "is the module").unwrap()), "{label}: {name}, {said}");
                if handle & 3 != 0 {
                    assert_eq!(free(p, handle).0, 1, "{label}: {name}");
                }
            }
        }
    });
}
