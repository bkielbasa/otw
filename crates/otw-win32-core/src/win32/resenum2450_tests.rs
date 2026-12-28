//! FindResource and FindResourceEx with a language, the EnumResource
//! calls, LoadString and a `.mui` satellite through its main file's
//! handle (#2450), against what Windows printed
//! (`testdata/resenum2450-windows.txt`, the probe
//! `scripts/windows-oracle/resenum2450.c`): the kept lines are replayed
//! by their labels, in 64- and 32-bit processes, on a file loaded as a
//! module, as a data file and as an image resource.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Proc;
use crate::kernel::memory::GuestMemory;
use crate::win32::gdi::dib_view_tests::Views;

const WINDOWS: &str = include_str!("testdata/resenum2450-windows.txt");

/// Where the tests keep a call's texts, its buffer and a word.
const TEXT: u32 = 0x11_0000;
const BUFFER: u32 = 0x11_4000;
const WORD: u32 = 0x11_5000;
/// The callbacks: bits 4-5 say which (types, names, languages), bit 0
/// the A form.
const CALLBACK: u64 = 0x7700_0000;

/// Every kept line that starts with `prefix`: (the label after it, what
/// Windows said).
fn lines(prefix: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    WINDOWS.lines().filter(|line| !line.starts_with('#')).filter_map(move |line| line.strip_prefix(prefix)?.split_once(": ").or_else(|| line.strip_prefix(prefix)?.strip_suffix(':').map(|label| (label, ""))))
}

fn said(label: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(label)?.strip_prefix(": ")).unwrap_or_else(|| panic!("no line {label:?}"))
}

// ── A file with resources ────────────────────────────────────────────

/// A type or a name: text as the file has it, or a number.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum K {
    N(&'static str),
    I(u32),
}

pub(super) type Res = (K, K, u16, Vec<u8>);

/// A resource section for the image address `rva`: the directory in the
/// order of `list` (a type, a name and a language where each first
/// comes).
fn section(rva: u32, list: &[Res]) -> Vec<u8> {
    let mut types: Vec<(K, Vec<(K, Vec<(u16, &[u8])>)>)> = Vec::new();
    for (kind, name, lang, data) in list {
        let at = types.iter().position(|(key, _)| key == kind).unwrap_or_else(|| {
            types.push((kind.clone(), Vec::new()));
            types.len() - 1
        });
        let names = &mut types[at].1;
        let at = names.iter().position(|(key, _)| key == name).unwrap_or_else(|| {
            names.push((name.clone(), Vec::new()));
            names.len() - 1
        });
        names[at].1.push((*lang, data));
    }
    let names: usize = types.iter().map(|(_, names)| names.len()).sum();
    let type_dirs = 16 + 8 * types.len();
    let lang_dirs = type_dirs + types.iter().map(|(_, names)| 16 + 8 * names.len()).sum::<usize>();
    let entries = lang_dirs + types.iter().flat_map(|(_, names)| names).map(|(_, langs)| 16 + 8 * langs.len()).sum::<usize>();
    let strings = entries + list.len() * 16;
    let _ = names;
    let mut out = vec![0u8; strings];
    let mut tail: Vec<u8> = Vec::new();
    fn put(out: &mut [u8], at: usize, value: u32) {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn header(out: &mut [u8], at: usize, keys: &[&K]) {
        let named = keys.iter().filter(|key| matches!(key, K::N(_))).count() as u16;
        out[at + 12..at + 14].copy_from_slice(&named.to_le_bytes());
        out[at + 14..at + 16].copy_from_slice(&(keys.len() as u16 - named).to_le_bytes());
    }
    let key = |tail: &mut Vec<u8>, key: &K| match key {
        K::I(id) => *id,
        K::N(name) => {
            let at = strings + tail.len();
            tail.extend_from_slice(&(name.encode_utf16().count() as u16).to_le_bytes());
            tail.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            tail.resize(tail.len().next_multiple_of(2), 0);
            0x8000_0000 | at as u32
        }
    };
    header(&mut out, 0, &types.iter().map(|(key, _)| key).collect::<Vec<_>>());
    let (mut type_at, mut lang_at, mut entry_at) = (type_dirs, lang_dirs, entries);
    for (index, (kind, names)) in types.iter().enumerate() {
        let id = key(&mut tail, kind);
        put(&mut out, 16 + index * 8, id);
        put(&mut out, 20 + index * 8, 0x8000_0000 | type_at as u32);
        header(&mut out, type_at, &names.iter().map(|(key, _)| key).collect::<Vec<_>>());
        for (index, (name, langs)) in names.iter().enumerate() {
            let id = key(&mut tail, name);
            put(&mut out, type_at + 16 + index * 8, id);
            put(&mut out, type_at + 20 + index * 8, 0x8000_0000 | lang_at as u32);
            out[lang_at + 14..lang_at + 16].copy_from_slice(&(langs.len() as u16).to_le_bytes());
            for (index, (lang, data)) in langs.iter().enumerate() {
                put(&mut out, lang_at + 16 + index * 8, u32::from(*lang));
                put(&mut out, lang_at + 20 + index * 8, entry_at as u32);
                tail.resize(tail.len().next_multiple_of(4), 0);
                put(&mut out, entry_at, rva + (strings + tail.len()) as u32);
                put(&mut out, entry_at + 4, data.len() as u32);
                tail.extend_from_slice(data);
                entry_at += 16;
            }
            lang_at += 16 + 8 * langs.len();
        }
        type_at += 16 + 8 * names.len();
    }
    out.extend_from_slice(&tail);
    out
}

/// A DLL with the resources `list` (none: no resource directory at all):
/// OTW's own image of a DLL without its mark, `machine`'s.
pub(super) fn dll(wide: bool, list: &[Res]) -> Vec<u8> {
    let exports = [crate::win32::system_exports::Export { ordinal: 1, name: Some("resenum2450_answer"), forward: None }];
    let mut bytes = crate::win32::system_files::image("probe2450.dll", if wide { 0x8664 } else { 0x014C }, &[0; 0x5C], &exports, &[]);
    bytes[0x40..0x54].fill(0);
    let u32_at = |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let u16_at = |bytes: &[u8], at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let pe = u32_at(&bytes, 0x3C) as usize;
    let optional = pe + 24;
    let directories = optional + if u16_at(&bytes, optional) == 0x20B { 112 } else { 96 };
    // (The resources are the last section.)
    let header = optional + u16_at(&bytes, pe + 20) as usize + (u16_at(&bytes, pe + 6) as usize - 1) * 40;
    let (rva, raw) = (u32_at(&bytes, header + 12), u32_at(&bytes, header + 20) as usize);
    let put = |bytes: &mut [u8], at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    if list.is_empty() {
        put(&mut bytes, directories + 16, 0);
        put(&mut bytes, directories + 20, 0);
        return bytes;
    }
    let resources = section(rva, list);
    bytes.truncate(raw);
    bytes.extend_from_slice(&resources);
    bytes.resize(bytes.len().next_multiple_of(0x200), 0);
    let length = resources.len() as u32;
    put(&mut bytes, header + 8, length);
    put(&mut bytes, header + 16, length.next_multiple_of(0x200));
    put(&mut bytes, directories + 20, length);
    put(&mut bytes, optional + 56, rva + length.next_multiple_of(0x1000));
    bytes
}

/// The probe's data: the language, then filler, `size` bytes.
fn data(lang: u16, size: usize) -> Vec<u8> {
    let mut bytes = vec![b'x'; size];
    bytes[..2].copy_from_slice(&lang.to_le_bytes());
    bytes
}

/// A string table block with the entries 1 and 3.
pub(super) fn strings(one: &str, three: &str) -> Vec<u8> {
    let mut block = Vec::new();
    for index in 0..16 {
        let text = [(1, one), (3, three)].into_iter().find(|(at, _)| *at == index).map_or("", |(_, text)| text);
        block.extend_from_slice(&(text.len() as u16).to_le_bytes());
        block.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    }
    block
}

/// A message table with the one message 0x100.
fn message(text: &str) -> Vec<u8> {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let size = (4 + units.len()).next_multiple_of(4);
    let mut table: Vec<u8> = [1u32, 0x100, 0x100, 16].into_iter().flat_map(u32::to_le_bytes).collect();
    table.extend_from_slice(&(size as u16).to_le_bytes());
    table.extend_from_slice(&1u16.to_le_bytes());
    table.extend_from_slice(&units);
    table.resize(16 + size, 0);
    table
}

/// The probe's "rich" file, its directory as UpdateResource wrote it
/// ("rich directory" and the probe's listing of it).
fn rich(wide: bool) -> Vec<u8> {
    let (rcdata, zebra) = (K::I(10), K::N("ZEBRA"));
    dll(
        wide,
        &[
            (K::N("#77"), K::I(1), 0x409, data(0x409, 31)),
            (K::N("APPLE"), K::I(3), 0x409, data(0x409, 30)),
            (zebra.clone(), K::N("\u{17C}\u{F3}\u{142}W"), 0x409, data(0x409, 29)),
            (zebra, K::I(1), 0x409, data(0x409, 28)),
            (K::I(6), K::I(1), 0x409, strings("en-one", "en-three")),
            (K::I(6), K::I(1), 0x415, strings("pl-jeden", "pl-trzy")),
            (K::I(6), K::I(5), 0x415, strings("pl-only", "")),
            (rcdata.clone(), K::N("#88"), 0x409, data(0x409, 32)),
            (rcdata.clone(), K::N("ALPHA"), 0x000, data(0x000, 25)),
            (rcdata.clone(), K::N("ALPHA"), 0x809, data(0x809, 26)),
            (rcdata.clone(), K::N("BETA"), 0x409, data(0x409, 24)),
            (rcdata.clone(), K::I(1), 0x407, data(0x407, 22)),
            (rcdata.clone(), K::I(1), 0x409, data(0x409, 20)),
            (rcdata.clone(), K::I(1), 0x415, data(0x415, 21)),
            (rcdata, K::I(2), 0x409, data(0x409, 23)),
            (K::I(11), K::I(1), 0x409, message("msg-en\r\n")),
            (K::I(11), K::I(1), 0x415, message("msg-pl\r\n")),
            (K::I(300), K::I(7), 0x415, data(0x415, 27)),
        ],
    )
}

/// The file `guest` (`C:\…`) on the test's drive.
pub(super) fn file(guest: &str, bytes: &[u8]) {
    let host = crate::win32::crt::drive_root().join(guest[3..].replace('\\', "/"));
    ::std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    ::std::fs::write(host, bytes).unwrap();
}

// ── The process ──────────────────────────────────────────────────────

/// The program's callbacks: each notes the handle it was given and its
/// type, name or language as the probe prints one, and says FALSE at the
/// call its parameter counts (0: never).
fn guest(m: &mut Views, func: u64, args: &[u64]) -> u64 {
    let level = ((func >> 4) & 3) as usize;
    let (key, stop) = (args[1 + level], args[2 + level]);
    let text = if level == 2 {
        format!("0x{key:X}")
    } else if key < 0x10000 {
        format!("#{key}")
    } else if func & 1 == 0 {
        shown(&crate::win32::unicode::read_wstr_at(m, key))
    } else {
        let bytes = crate::win32::read_ansi(m, key as u32, 64);
        format!("\"{}\"", bytes.iter().map(|&b| if (0x20..0x7F).contains(&b) && b != b'"' { (b as char).to_string() } else { format!("\\x{b:02X}") }).collect::<String>())
    };
    m.seen.push(format!("{:x}|{text}", args[0]));
    u64::from(stop == 0 || m.seen.len() as u64 != stop)
}

/// Text as the probe prints it: quoted, what is not printable ASCII as
/// `\uXXXX`.
fn shown(units: &[u16]) -> String {
    let inner: String = units.iter().map(|&unit| if (0x20..0x7F).contains(&unit) && unit != 0x22 { (unit as u8 as char).to_string() } else { format!("\\u{unit:04X}") }).collect();
    format!("\"{inner}\"")
}

/// A token of a label: `#10`, or `"text"` (with the probe's `\uXXXX`).
/// The token and what follows it.
fn token(text: &str) -> (K2, &str) {
    if let Some(rest) = text.strip_prefix('#') {
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        return (K2::Id(rest[..digits].parse().unwrap()), rest[digits..].trim_start());
    }
    let inner = &text[1..];
    let end = inner.find('"').unwrap();
    let mut units = Vec::new();
    let mut chars = inner[..end].chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'u') {
            chars.next();
            let hex: String = chars.by_ref().take(4).collect();
            units.push(u16::from_str_radix(&hex, 16).unwrap());
        } else {
            units.push(c as u16);
        }
    }
    (K2::Text(units), inner[end + 1..].trim_start())
}

#[derive(Clone, Debug)]
enum K2 {
    Id(u32),
    Text(Vec<u16>),
}

/// `key` as an argument: the number, or its text (UTF-16, or ANSI for an
/// A call) in the process's memory at `slot`.
fn given(p: &mut Proc, key: &K2, ansi: bool, slot: u32) -> u64 {
    match key {
        K2::Id(id) => u64::from(*id),
        K2::Text(units) => {
            let bytes: Vec<u8> = if ansi { units.iter().map(|&unit| unit as u8).chain([0]).collect() } else { units.iter().chain(&[0]).flat_map(|unit| unit.to_le_bytes()).collect() };
            p.m.write_bytes(TEXT + slot * 0x200, &bytes).unwrap();
            u64::from(TEXT + slot * 0x200)
        }
    }
}

fn hex(text: &str) -> u64 {
    u64::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// One of the EnumResource calls by its label ("names ExW of #10 flags
/// 0x2 lang 0x0", "types W stopped at 2 only", "langs W without a
/// callback"), as the probe prints its answer. None for another label.
fn enumeration(p: &mut Proc, handle: u64, label: &str) -> Option<String> {
    let (what, rest) = label.split_once(' ')?;
    let level = ["types", "names", "langs"].iter().position(|name| *name == what)?;
    let (form, mut rest) = rest.split_once(' ').unwrap_or((rest, ""));
    if !matches!(form, "W" | "A" | "ExW" | "ExA") {
        return None;
    }
    let (ansi, ex) = (form.ends_with('A'), form.starts_with("Ex"));
    let no_callback = rest == "without a callback";
    let mut asked = Vec::new();
    if no_callback {
        asked = vec![K2::Id(10), K2::Id(1)];
        asked.truncate(level);
        rest = "";
    } else if level > 0 {
        rest = rest.strip_prefix("of ")?;
        for _ in 0..level {
            let (key, after) = token(rest);
            asked.push(key);
            rest = after;
        }
    }
    let (mut stop, mut flags, mut lang) = (0u64, 0u64, 0u64);
    if let Some(at) = rest.strip_prefix("stopped at ") {
        stop = if at.starts_with("the last") { 5 } else { at.split(' ').next()?.parse().ok()? };
    } else if let Some(more) = rest.strip_prefix("flags ") {
        let (f, l) = more.split_once(" lang ")?;
        (flags, lang) = (hex(f), hex(l));
    } else if !rest.is_empty() {
        return None;
    }
    let callback = if no_callback { 0 } else { CALLBACK | (level as u64) << 4 | u64::from(ansi) };
    let mut args = vec![handle];
    for (slot, key) in asked.iter().enumerate() {
        args.push(given(p, key, ansi, slot as u32));
    }
    args.extend([callback, stop]);
    if ex {
        args.extend([flags, lang]);
    }
    let name = format!("EnumResource{}{}{}", ["Types", "Names", "Languages"][level], if ex { "Ex" } else { "" }, if ansi { "A" } else { "W" });
    p.m.seen.clear();
    let (value, error) = p.call("kernel32.dll", &name, &args);
    let seen = core::mem::take(&mut p.m.seen);
    if no_callback {
        return Some(format!("ret {value} err {error}"));
    }
    let mut texts = Vec::new();
    for note in &seen {
        let (module, text) = note.split_once('|').unwrap();
        assert_eq!(u64::from_str_radix(module, 16).unwrap(), handle, "{label}: the callback's module");
        texts.push(text);
    }
    Some(format!("ret {value} err {error} calls {}:{}{}", seen.len(), if seen.is_empty() { "" } else { " " }, texts.join(" ")).trim_end_matches(": ").to_string())
}

/// FindResource (`lang` None) or FindResourceEx of `kind`, `name`: the
/// data's address and size, or the last error.
fn find(p: &mut Proc, handle: u64, kind: &K2, name: &K2, lang: Option<u64>, ansi: bool) -> Result<(u64, u64, u32), u32> {
    let (kind, name) = (given(p, kind, ansi, 0), given(p, name, ansi, 1));
    let suffix = if ansi { "A" } else { "W" };
    let (found, error) = match lang {
        None => p.call("kernel32.dll", &format!("FindResource{suffix}"), &[handle, name, kind]),
        Some(lang) => p.call("kernel32.dll", &format!("FindResourceEx{suffix}"), &[handle, kind, name, lang]),
    };
    if found == 0 {
        return Err(error);
    }
    let size = p.k32("SizeofResource", &[handle, found]);
    let loaded = p.k32("LoadResource", &[handle, found]);
    let locked = p.k32("LockResource", &[loaded]);
    assert_eq!(loaded, locked, "LockResource is LoadResource's");
    Ok((locked, size, error))
}

/// What the probe prints of a find: the language the data starts with,
/// or the error.
fn tag(p: &mut Proc, found: Result<(u64, u64, u32), u32>) -> String {
    match found {
        Ok((at, _, _)) => format!("0x{:X}", u16::from_le_bytes(p.m.read_bytes(at as u32, 2).unwrap().try_into().unwrap())),
        Err(error) => format!("err {error}"),
    }
}

/// The ask of a label: "plain" (None) or "ex 0x409".
fn ask(text: &str) -> Option<u64> {
    text.strip_prefix("ex ").map(hex)
}

/// LoadStringW of `id` into `capacity` units, as the probe prints it.
fn string_w(p: &mut Proc, handle: u64, id: u64, capacity: u64) -> String {
    p.m.write_bytes(BUFFER, &[0; 128]).unwrap();
    p.m.write_bytes(BUFFER, b"?\0").unwrap();
    let (length, error) = p.call("user32.dll", "LoadStringW", &[handle, id, u64::from(BUFFER), capacity]);
    let text = crate::win32::unicode::read_wstr_at(&mut p.m, u64::from(BUFFER));
    format!("{length} {} err {error}", shown(&text))
}

/// LoadStringW with a buffer length of 0: the length, the text the
/// pointer is at and whether it is within `span` bytes of the handle's
/// view.
fn string_pointer(p: &mut Proc, handle: u64, id: u64, span: u64) -> String {
    p.m.write_bytes(WORD, &[0; 8]).unwrap();
    let (length, error) = p.call("user32.dll", "LoadStringW", &[handle, id, u64::from(WORD), 0]);
    let pointer = p.word(WORD);
    if pointer == 0 {
        return format!("{length} no pointer err {error}");
    }
    let bytes = p.m.read_bytes(pointer as u32, length as usize * 2).unwrap();
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    format!("{length} {} inside {} err {error}", shown(&units), u64::from(pointer >= handle & !3 && pointer - (handle & !3) < span))
}

fn string_a(p: &mut Proc, handle: u64, id: u64, capacity: u64) -> String {
    p.m.write_bytes(BUFFER, &[0; 64]).unwrap();
    p.m.write_bytes(BUFFER, b"?").unwrap();
    let (length, error) = p.call("user32.dll", "LoadStringA", &[handle, id, u64::from(BUFFER), capacity]);
    let text = crate::win32::read_ansi(&mut p.m, BUFFER, 64);
    format!("{} \"{}\" err {error}", length as u32 as i32, String::from_utf8_lossy(&text))
}

/// The parts of a printed line (`A; B; C`), each answered by `answer`
/// last to first, as the probe's compiler evaluated them.
fn parts(line: &str, mut answer: impl FnMut(&str) -> String) -> String {
    let mut answers: Vec<String> = line.rsplit("; ").map(|part| answer(part)).collect();
    answers.reverse();
    answers.join("; ")
}

/// A file of the test's drive loaded each way the probe loads one: the
/// way's name, the handle and the bytes the view is long.
fn ways(p: &mut Proc, path: &str, length: usize) -> Vec<(&'static str, u64, u64)> {
    let load = |p: &mut Proc, flags: u64| {
        let text = p.text(path);
        let (handle, error) = p.call("kernel32.dll", "LoadLibraryExA", &[text, 0, flags]);
        assert_ne!(handle, 0, "{path} with {flags:#x}: {error}");
        handle
    };
    // (The image's size, which is the view's or more.)
    let _ = length;
    let bytes = ::std::fs::read(crate::win32::crt::drive_root().join(path[3..].replace('\\', "/"))).unwrap();
    let pe = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
    let span = u64::from(u32::from_le_bytes(bytes[pe + 80..pe + 84].try_into().unwrap()));
    // (The two data files first: of a file that is a loaded module
    // LoadLibraryEx gives the module, #2420.)
    let (datafile, resource) = (load(p, 0x2), load(p, 0x20));
    // A module: the image, in the process's list of modules.
    let image = load(p, 0x20);
    assert_ne!(image, resource, "{path}: a view of its own each time");
    let base = (image & !3) as u32;
    let name = path.rsplit('\\').next().unwrap().to_string();
    p.ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name, image_base: base, size: span as u32, path: path.as_bytes().to_vec(), ..Default::default() });
    vec![("module", u64::from(base), span), ("datafile", datafile, span), ("image", resource, span)]
}

/// Both kinds of process, each with a drive of its own and the
/// callbacks.
fn both(name: &str, mut test: impl FnMut(&mut Proc)) {
    for wide in [true, false] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("{name}-{}", if wide { 64 } else { 32 }));
        let mut p = Proc::new(wide);
        p.m.guest = Some(guest);
        test(&mut p);
        p.end();
    }
}

// ── The tests ────────────────────────────────────────────────────────

#[test]
fn the_enumerations_call_back_in_the_directorys_order_and_stop_and_fail_as_on_windows() {
    both("resenum2450-enum", |p| {
        let bytes = rich(p.wide);
        file("C:\\w\\rich2450.dll", &bytes);
        for (way, handle, _) in ways(p, "C:\\w\\rich2450.dll", bytes.len()) {
            let mut replayed = 0;
            for (label, windows) in lines("module ") {
                // (The callback of a test cannot set a last error: "and
                // sets 1234" is the stop alone. An A callback's name is
                // ASCII here.)
                if label.contains("zebra\"") && label.starts_with("names A") {
                    continue;
                }
                if let Some(ours) = enumeration(p, handle, label) {
                    assert_eq!(ours, windows, "{way}: {label}, {} bits", if p.wide { 64 } else { 32 });
                    replayed += 1;
                }
            }
            assert_eq!(replayed, 65, "{way}: the kept enumerations");
        }
        // A file with no resources, and a handle that is no module's.
        file("C:\\w\\none2450.dll", &dll(p.wide, &[]));
        for (way, handle, _) in ways(p, "C:\\w\\none2450.dll", 0x1000) {
            for (label, windows) in lines("none module ") {
                if let Some(ours) = enumeration(p, handle, label) {
                    assert_eq!(ours, windows, "{way}: none, {label}");
                }
            }
        }
        for (label, windows) in lines("no module ") {
            if let Some(ours) = enumeration(p, 0x1234_0000, label) {
                assert_eq!(ours, windows, "no module, {label}");
            }
        }
    });
}

#[test]
fn an_enumeration_is_in_the_files_order_not_sorted() {
    both("resenum2450-swapped", |p| {
        // (The probe's "swapped" file: types 10 and 6 the other way round.)
        let bytes = dll(p.wide, &[(K::N("APPLE"), K::I(3), 0x409, data(0x409, 30)), (K::I(10), K::I(1), 0x409, data(0x409, 20)), (K::I(6), K::I(1), 0x409, strings("a", "b")), (K::I(11), K::I(1), 0x409, message("m"))]);
        file("C:\\w\\swapped.dll", &bytes);
        let windows = said("swapped module types W");
        assert!(windows.ends_with("#10 #6 #11 #300"), "{windows}");
        for (way, handle, _) in ways(p, "C:\\w\\swapped.dll", bytes.len()) {
            assert_eq!(enumeration(p, handle, "types W").unwrap(), "ret 1 err 57005 calls 4: \"APPLE\" #10 #6 #11", "{way}");
        }
    });
}

#[test]
fn find_resource_finds_the_language_and_names_what_is_missing_as_on_windows() {
    both("resenum2450-find", |p| {
        let bytes = rich(p.wide);
        file("C:\\w\\rich2450.dll", &bytes);
        for (way, handle, span) in ways(p, "C:\\w\\rich2450.dll", bytes.len()) {
            let mut replayed = 0;
            for (label, windows) in lines("module find ") {
                let ours = if let Some(kind) = label.strip_prefix("type ").and_then(|rest| rest.strip_suffix(" name #1")) {
                    // "find type T name #1: plain X; ex 0x409 X"
                    let kind = token(kind).0;
                    parts(windows, |part| {
                        let asked = part.rsplit_once(' ').map_or(part, |(asked, _)| asked);
                        let asked = if asked.ends_with("err") { asked.rsplit_once(' ').unwrap().0 } else { asked };
                        format!("{asked} {}", { let found = find(p, handle, &kind, &K2::Id(1), ask(asked), false); tag(p, found) })
                    })
                } else if let Some(name) = label.strip_prefix("#10 name ") {
                    let name = token(name).0;
                    parts(windows, |part| {
                        let asked = part.rsplit_once(' ').map_or(part, |(asked, _)| asked);
                        let asked = if asked.ends_with("err") { asked.rsplit_once(' ').unwrap().0 } else { asked };
                        format!("{asked} {}", { let found = find(p, handle, &K2::Id(10), &name, ask(asked), false); tag(p, found) })
                    })
                } else if label == "plain" || label.starts_with("ex ") {
                    // "find ex 0x409: #10 #1 X; #10 "ALPHA" X; ...; #6 #1 found"
                    parts(windows, |part| {
                        let (kind, rest) = token(part);
                        let (name, _) = token(rest);
                        let found = find(p, handle, &kind, &name, ask(label), false);
                        let text = match (&kind, &found) {
                            (K2::Id(6), Ok(_)) => "found".to_string(),
                            _ => tag(p, found),
                        };
                        format!("{} {} {text}", shown_key(&kind), shown_key(&name))
                    })
                } else {
                    continue;
                };
                assert_eq!(ours, windows, "{way}: find {label}, {} bits", if p.wide { 64 } else { 32 });
                replayed += 1;
            }
            assert_eq!(replayed, 10 + 19 + 13, "{way}: the kept finds");
            // A found resource: its size, its bytes in the module, the
            // last error left.
            let windows = said("module found");
            let (at, size, error) = find(p, handle, &K2::Id(10), &K2::Id(1), Some(0x415), false).unwrap();
            let inside = u64::from(at >= handle & !3 && at - (handle & !3) < span);
            assert_eq!(format!("#10 #1 0x415 is 0x415 size {size} inside {inside} locked-is-loaded 1 err {error}"), windows, "{way}");
            // The A calls.
            let windows = said("module find A");
            let zebra = K2::Text("zebra".encode_utf16().collect());
            let alpha = K2::Text("alpha".encode_utf16().collect());
            let hash = |text: &str| K2::Text(text.encode_utf16().collect());
            let asks: [(&str, K2, K2, Option<u64>); 8] = [
                ("#10 #1 plain", K2::Id(10), K2::Id(1), None),
                ("ex 0x415", K2::Id(10), K2::Id(1), Some(0x415)),
                ("ex 0x419", K2::Id(10), K2::Id(1), Some(0x419)),
                ("\"#10\" \"#1\"", hash("#10"), hash("#1"), None),
                ("\"zebra\" #1", zebra, K2::Id(1), None),
                ("#10 \"alpha\" ex 0x809", K2::Id(10), alpha, Some(0x809)),
                ("#10 #999", K2::Id(10), K2::Id(999), None),
                ("#999 #1", K2::Id(999), K2::Id(1), None),
            ];
            let ours: Vec<String> = asks
                .iter()
                .map(|(label, kind, name, lang)| match find(p, handle, kind, name, *lang, true) {
                    Ok((at, size, error)) => format!("{label} {} size {size} err {error}", tag(p, Ok((at, size, error)))),
                    Err(error) => format!("{label} err {error}"),
                })
                .collect();
            assert_eq!(ours.join("; "), windows, "{way}: the A calls");
            // No resource handle.
            let windows = said("module no resource");
            let (size, first) = p.call("kernel32.dll", "SizeofResource", &[handle, 0]);
            let (loaded, second) = p.call("kernel32.dll", "LoadResource", &[handle, 0]);
            let (locked, third) = p.call("kernel32.dll", "LockResource", &[0]);
            assert_eq!(format!("SizeofResource {size} err {first}; LoadResource {loaded} err {second}; LockResource {locked} err {third}"), windows, "{way}");
        }
        file("C:\\w\\none2450.dll", &dll(p.wide, &[]));
        for (way, handle, _) in ways(p, "C:\\w\\none2450.dll", 0x1000) {
            let windows = said("none module");
            let plain = find(p, handle, &K2::Id(10), &K2::Id(1), None, false);
            let ex = find(p, handle, &K2::Id(10), &K2::Id(1), Some(0x409), false);
            let ours = format!("find {}; ex 0x409 {}; string {}; string pointer {}", tag(p, plain), tag(p, ex), string_w(p, handle, 1, 64), string_pointer(p, handle, 1, 0x1000));
            assert_eq!(ours, windows, "{way}: no resources");
        }
    });
}

fn shown_key(key: &K2) -> String {
    match key {
        K2::Id(id) => format!("#{id}"),
        K2::Text(units) => shown(units),
    }
}

#[test]
fn load_string_gives_the_text_its_place_in_the_resource_and_windows_last_errors() {
    both("resenum2450-strings", |p| {
        let bytes = rich(p.wide);
        file("C:\\w\\rich2450.dll", &bytes);
        for (way, handle, span) in ways(p, "C:\\w\\rich2450.dll", bytes.len()) {
            let number = |text: &str| text.parse::<u64>().unwrap();
            // "1 6 "en-one" err 57005": the string's number first.
            let windows = said("module string W");
            assert_eq!(parts(windows, |part| format!("{} {}", part.split(' ').next().unwrap(), string_w(p, handle, number(part.split(' ').next().unwrap()), 64))), windows, "{way}");
            // "1 in 3 2 "en" err 57005": the number and the buffer's length.
            let windows = said("module string W cut");
            let cut = |part: &str| {
                let words: Vec<&str> = part.split(' ').collect();
                (number(words[0]), number(words[2]))
            };
            assert_eq!(parts(windows, |part| { let (id, capacity) = cut(part); format!("{id} in {capacity} {}", string_w(p, handle, id, capacity)) }), windows, "{way}");
            let windows = said("module string W pointer");
            assert_eq!(parts(windows, |part| format!("{} {}", part.split(' ').next().unwrap(), string_pointer(p, handle, number(part.split(' ').next().unwrap()), span))), windows, "{way}");
            let windows = said("module string A");
            let ours = parts(windows, |part| {
                let words: Vec<&str> = part.split(' ').collect();
                if words[1] == "in" {
                    format!("{} in {} {}", words[0], words[2], string_a(p, handle, number(words[0]), number(words[2])))
                } else {
                    format!("{} {}", words[0], string_a(p, handle, number(words[0]), 64))
                }
            });
            assert_eq!(ours, windows, "{way}");
            for (label, id, capacity) in [("1 with no buffer and length 0", 1u64, 0u64), ("1 with no buffer and length 8", 1, 8), ("100 with no buffer and length 0", 100, 0)] {
                let (length, error) = p.call("user32.dll", "LoadStringW", &[handle, id, 0, capacity]);
                assert_eq!(format!("ret {length} err {error}"), said(&format!("module string W {label}")), "{way}: {label}");
            }
            // A message that is not there (the issue's last error).
            let windows = said("module message 0x999");
            let (length, error) = p.call("kernel32.dll", "FormatMessageW", &[0x800 | 0x200, handle, 0x999, 0, u64::from(BUFFER), 64, 0]);
            assert!(windows.starts_with(&format!("lang 0x0 {length} \"\" err {error}")), "{way}: {windows}, ours {length} err {error}");
            let (length, _) = p.call("kernel32.dll", "FormatMessageW", &[0x800 | 0x200, handle, 0x100, 0, u64::from(BUFFER), 64, 0]);
            assert!(said("module message 0x100").starts_with(&format!("lang 0x0 {length} \"msg-en..\"")), "{way}: {length}");
        }
    });
}

/// The thread's preferred UI languages as the probe's state `state` sets
/// them (the default: none).
fn thread_languages(p: &mut Proc, state: &str) {
    let names = state.strip_prefix("thread preferred ").unwrap_or("");
    let list: Vec<u8> = names.split(' ').filter(|name| !name.is_empty()).flat_map(|name| name.encode_utf16().chain([0])).chain([0, 0]).flat_map(u16::to_le_bytes).collect();
    p.m.write_bytes(TEXT + 0x1000, &list).unwrap();
    p.m.write_bytes(WORD, &[0; 8]).unwrap();
    let (set, _) = p.call("kernel32.dll", "SetThreadPreferredUILanguages", &[8, if names.is_empty() { 0 } else { u64::from(TEXT + 0x1000) }, u64::from(WORD)]);
    let windows = said(&format!("state {state}"));
    assert!(windows.starts_with(&format!("set 0x{set:X} count {}", p.m.read_u32(WORD).unwrap())), "{state}: {windows}");
    let ui = p.k32("GetThreadUILanguage", &[]);
    assert!(windows.contains(&format!("thread UI 0x{ui:X};")), "{state}: {windows}, ours {ui:#x}");
}

#[test]
fn the_language_found_where_none_is_asked_for_follows_the_threads_languages_as_on_windows() {
    both("resenum2450-order", |p| {
        let mut replayed = 0;
        for state in ["default", "thread preferred de-DE pl-PL", "thread preferred pl-PL", "thread preferred pl"] {
            thread_languages(p, state);
            for (label, windows) in lines("order ") {
                let Some(set) = label.strip_prefix(state).and_then(|rest| rest.strip_prefix(" module of ")) else { continue };
                // (As UpdateResource writes a name's languages: in order.)
                let mut languages: Vec<u16> = set.split(' ').map(|lang| hex(lang) as u16).collect();
                languages.sort_unstable();
                let texts: Vec<String> = languages.iter().map(|lang| format!("0x{lang:X}")).collect();
                let list: Vec<Res> = languages
                    .iter()
                    .enumerate()
                    .flat_map(|(index, &lang)| [(K::I(6), K::I(1), lang, strings(&texts[index], "")), (K::I(10), K::I(1), lang, data(lang, 16 + index))])
                    .collect();
                let path = format!("C:\\w\\set-{replayed}.dll");
                let bytes = dll(p.wide, &list);
                file(&path, &bytes);
                for (way, handle, _) in ways(p, &path, bytes.len()) {
                    let ours = parts(windows, |part| {
                        if part.starts_with("string ") {
                            let (length, error) = p.call("user32.dll", "LoadStringW", &[handle, 1, u64::from(BUFFER), 32]);
                            let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut p.m, u64::from(BUFFER)));
                            return if length == 0 { format!("string err {error}") } else { format!("string {text}") };
                        }
                        let asked = if part.starts_with("plain") { "plain" } else { part.splitn(3, ' ').take(2).collect::<Vec<_>>().join(" ").leak() };
                        let found = find(p, handle, &K2::Id(10), &K2::Id(1), ask(asked), false);
                        format!("{asked} {}", tag(p, found))
                    });
                    assert_eq!(ours, windows, "{way}: {label}, {} bits", if p.wide { 64 } else { 32 });
                }
                replayed += 1;
            }
        }
        assert_eq!(replayed, 17 + 4 + 2 + 2);
        thread_languages(p, "default");
    });
}

// ── A file with satellites ───────────────────────────────────────────

/// A "MUI" resource as the resource compiler writes its start: the
/// signature, the size, the version, and at 16 the file's kind (0x21 the
/// main file, 0x22 a satellite: "mui resource of main", "… of satellite").
pub(super) fn mui_resource(main: bool) -> Vec<u8> {
    let size: u32 = if main { 208 } else { 184 };
    let mut bytes: Vec<u8> = [0xFECD_FECD, size, 0x1_0000, 0, if main { 0x21 } else { 0x22 }, 0, if main { 2 } else { 0 }, 0xD2A2_6F7A].into_iter().flat_map(u32::to_le_bytes).collect();
    bytes.resize(size as usize, 0);
    bytes
}

fn main_file(wide: bool) -> Vec<u8> {
    dll(wide, &[(K::N("MUI"), K::I(1), 0x409, mui_resource(true)), (K::I(10), K::I(5), 0x409, b"neutral-five".to_vec()), (K::I(301), K::I(7), 0x409, b"neutral-seven".to_vec())])
}

fn satellite(wide: bool, lang: u16, one: &str, three: &str, far: &str) -> Vec<u8> {
    dll(
        wide,
        &[
            (K::N("MUI"), K::I(1), lang, mui_resource(false)),
            (K::N("PICT"), K::I(8), lang, b"localized-eight".to_vec()),
            (K::I(6), K::I(1), lang, strings(one, three)),
            (K::I(6), K::I(5), lang, strings(far, "")),
            (K::I(300), K::I(6), lang, b"localized-six".to_vec()),
        ],
    )
}

/// The probe's files: the main file with its en-US and pl-PL satellites,
/// the same file with a de-DE one only, alone, and a file with no
/// resources with a satellite beside it.
fn mui_files(wide: bool) -> usize {
    let main = main_file(wide);
    file("C:\\w\\mui2450.dll", &main);
    file("C:\\w\\en-US\\mui2450.dll.mui", &satellite(wide, 0x409, "en-one", "en-three", "en-far"));
    file("C:\\w\\pl-PL\\mui2450.dll.mui", &satellite(wide, 0x415, "pl-jeden", "pl-trzy", "pl-daleko"));
    file("C:\\w\\muib2450.dll", &main);
    file("C:\\w\\de-DE\\muib2450.dll.mui", &satellite(wide, 0x407, "de-eins", "de-drei", "de-weit"));
    file("C:\\w\\alone\\mui2450.dll", &main);
    file("C:\\w\\nomui2450.dll", &dll(wide, &[]));
    file("C:\\w\\en-US\\nomui2450.dll.mui", &satellite(wide, 0x409, "en-one", "en-three", "en-far"));
    main.len()
}

/// What the probe prints of a find in a file with satellites: the size,
/// whether the bytes are in the handle's own view, the last error.
fn place(p: &mut Proc, handle: u64, span: u64, found: Result<(u64, u64, u32), u32>) -> String {
    let _ = p;
    match found {
        Ok((at, size, error)) => format!("found size {size} inside {} err {error}", u64::from(at >= handle & !3 && at - (handle & !3) < span)),
        Err(error) => format!("err {error}"),
    }
}

/// "find LANG: #6 #1 X; #10 #5 X; ...", each part its type and name.
fn mui_finds(p: &mut Proc, handle: u64, span: u64, asked: &str, windows: &str) -> String {
    parts(windows, |part| {
        let (kind, rest) = token(part);
        let (name, _) = token(rest);
        let found = find(p, handle, &kind, &name, ask(asked), false);
        format!("{} {} {}", shown_key(&kind), shown_key(&name), place(p, handle, span, found))
    })
}

/// "string: 1 X; 3 X; 65 X; 100 X; pointer 1 X".
fn mui_strings(p: &mut Proc, handle: u64, span: u64, windows: &str) -> String {
    parts(windows, |part| match part.strip_prefix("pointer ") {
        Some(_) => format!("pointer 1 {}", string_pointer(p, handle, 1, span)),
        None => {
            let id = part.split(' ').next().unwrap();
            format!("{id} {}", string_w(p, handle, id.parse().unwrap(), 64))
        }
    })
}

#[test]
fn a_satellites_resources_are_found_and_listed_through_the_main_files_handle() {
    both("resenum2450-mui", |p| {
        let length = mui_files(p.wide);
        for (way, handle, span) in ways(p, "C:\\w\\mui2450.dll", length) {
            let bits = if p.wide { 64 } else { 32 };
            let windows = said("mui main module string");
            assert_eq!(mui_strings(p, handle, span, windows), windows, "{way}, {bits} bits");
            for asked in ["plain", "ex 0x409", "ex 0x415", "ex 0x407"] {
                let windows = said(&format!("mui main module find {asked}"));
                assert_eq!(mui_finds(p, handle, span, asked, windows), windows, "{way}: find {asked}, {bits} bits");
            }
            let mut replayed = 0;
            for (label, windows) in lines("mui main module ") {
                if let Some(ours) = enumeration(p, handle, label) {
                    assert_eq!(ours, windows, "{way}: {label}, {bits} bits");
                    replayed += 1;
                }
            }
            assert_eq!(replayed, 11 + 17, "{way}: the kept enumerations");
        }
        // The satellite loaded itself is a file like any other.
        for (way, handle, span) in ways(p, "C:\\w\\en-US\\mui2450.dll.mui", length) {
            let windows = said("mui satellite itself module string");
            assert_eq!(mui_strings(p, handle, span, windows), windows, "{way}");
            let windows = said("mui satellite itself module find plain");
            assert_eq!(mui_finds(p, handle, span, "plain", windows), windows, "{way}");
            assert_eq!(enumeration(p, handle, "types W").unwrap(), said("mui satellite itself module types W"), "{way}");
        }
        // No satellite of the thread's languages; none at all; no "MUI"
        // resource in the file.
        for (way, handle, span) in ways(p, "C:\\w\\muib2450.dll", length) {
            for asked in ["ex 0x407", "plain"] {
                let windows = said(&format!("mui german only module find {asked}"));
                // (The probe had asked for the user's satellite before
                // this line: not found the first time.)
                if asked == "plain" {
                    assert_eq!(find(p, handle, &K2::Id(6), &K2::Id(1), None, false), Err(15100), "{way}: the first time");
                }
                assert_eq!(mui_finds(p, handle, span, asked, windows), windows, "{way}: german only, find {asked}");
            }
            assert_eq!(enumeration(p, handle, "types W").unwrap(), said("mui german only module types W"), "{way}");
        }
        for (way, handle, span) in ways(p, "C:\\w\\alone\\mui2450.dll", length) {
            let windows = said("mui alone module string");
            assert_eq!(mui_strings(p, handle, span, windows), windows, "{way}: alone");
            let windows = said("mui alone module find ex 0x407");
            assert_eq!(mui_finds(p, handle, span, "ex 0x407", windows), windows, "{way}: alone");
        }
        for (way, handle, span) in ways(p, "C:\\w\\nomui2450.dll", 0x1000) {
            let windows = said("mui no MUI resource module string");
            assert_eq!(mui_strings(p, handle, span, windows), windows, "{way}: no MUI resource");
        }
    });
}

#[test]
fn the_satellite_that_answers_is_the_first_of_the_threads_languages_that_has_one() {
    both("resenum2450-mui-states", |p| {
        let length = mui_files(p.wide);
        for (round, state) in ["default", "thread preferred pl-PL", "thread preferred de-DE pl-PL", "thread preferred pl"].into_iter().enumerate() {
            thread_languages(p, state);
            // (The probe loaded its files anew in each state: a copy of
            // each here, with the satellites'.)
            let folder = format!("C:\\w\\r{round}");
            let host = |guest: &str| crate::win32::crt::drive_root().join(guest[3..].replace('\\', "/"));
            for name in ["mui2450.dll", "muib2450.dll", "en-US\\mui2450.dll.mui", "pl-PL\\mui2450.dll.mui", "de-DE\\muib2450.dll.mui"] {
                file(&format!("{folder}\\{name}"), &::std::fs::read(host(&format!("C:\\w\\{name}"))).unwrap());
            }
            for (kind, name) in [("main", "mui2450.dll"), ("german only", "muib2450.dll")] {
                let Some(windows) = lines("mui in ").find_map(|(label, windows)| (label == format!("{state}, {kind} module")).then_some(windows)) else { continue };
                let (handle, span) = { let all = ways(p, &format!("{folder}\\{name}"), length); (all[1].1, all[1].2) };
                let ours = parts(windows, |part| {
                    if let Some(rest) = part.strip_prefix("string 1 ") {
                        let _ = rest;
                        return format!("string 1 {}", string_w(p, handle, 1, 64));
                    }
                    let asked = if let Some(rest) = part.strip_prefix("find #6 #1 ") { rest } else { part };
                    let asked = if asked.starts_with("plain") { "plain" } else { asked.splitn(3, ' ').take(2).collect::<Vec<_>>().join(" ").leak() };
                    let found = find(p, handle, &K2::Id(6), &K2::Id(1), ask(asked), false);
                    format!("{}{asked} {}", if part.starts_with("find ") { "find #6 #1 " } else { "" }, place(p, handle, span, found))
                });
                assert_eq!(ours, windows, "{state}: {kind}, {} bits", if p.wide { 64 } else { 32 });
            }
        }
        thread_languages(p, "default");
    });
}
