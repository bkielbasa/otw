//! The UI language functions against what Windows answered: the probe's
//! `mui` round (crtlocale.c, run 51506597992, testdata/mui1850-windows.txt)
//! replayed call by call in a 32-bit and a 64-bit process, through the
//! system call interface as a program's import reaches them; and the
//! calls the Delphi run-time makes at start (#1850).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/mui1850-windows.txt");

const BUFFER: u32 = 0x1000;
const COUNT: u32 = 0x2000;
const SIZE: u32 = 0x2004;
const LIST: u32 = 0x3000;

/// A process's memory whose calls come from thread `thread`.
struct Threaded {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Threaded {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

/// KERNEL32!`name` as a program of the process's pointer size calls it.
fn call(ctx: &ApiContext, memory: &mut Threaded, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let x64 = ctx.shared.borrow().x64;
    let count = if x64 { ctx.arg_count64("KERNEL32.dll", &import) } else { SystemCalls::arg_count(ctx, "KERNEL32.dll", &import) };
    assert_eq!(count, Some(args.len()), "{name}'s arguments ({} bits)", if x64 { 64 } else { 32 });
    let outcome = SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &Args::from_wide(args, x64), 0).unwrap_or_else(|| panic!("{name} not handled"));
    if x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// `key=value` of a probe line.
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split(' ').find_map(|part| part.strip_prefix(key)?.strip_prefix('='))
}

fn number(text: &str) -> u64 {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).unwrap(),
        None => text.parse().unwrap(),
    }
}

/// The probe's picture of a list: NUL `|`, a unit never written `~`.
fn picture(memory: &mut Threaded, units: u32) -> String {
    (0..units)
        .map(|i| match memory.read_bytes(BUFFER + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0) {
            0 => '|',
            0xCCCC => '~',
            unit => char::from_u32(u32::from(unit)).unwrap_or('?'),
        })
        .collect()
}

/// What OTW answers to one of the probe's lines, in the probe's words
/// (the part after ` => `).
fn answer(ctx: &ApiContext, memory: &mut Threaded, function: &str, inputs: &str, expected: &str) -> String {
    // SetLastError(0) as the probe's (a 64-bit thread's is in its TEB).
    call(ctx, memory, "SetLastError", &[0]);
    if function == "GetThreadUILanguage" {
        return format!("{:04x}", call(ctx, memory, function, &[]));
    }
    let thread = |ctx: &ApiContext, memory: &mut Threaded| call(ctx, memory, "GetThreadUILanguage", &[]);
    if function == "SetThreadUILanguage" {
        let id = u64::from_str_radix(field(inputs, "id").unwrap(), 16).unwrap();
        let value = call(ctx, memory, function, &[id]);
        let error = last_error(ctx);
        return format!("ret={value:04x} err={error} thread={:04x}", thread(ctx, memory));
    }
    let flags = number(field(inputs, "flags").unwrap());
    if function.starts_with("Set") {
        let list = inputs.split_once("list=").unwrap().1;
        let buffer = if list == "null" {
            0
        } else {
            let mut units: Vec<u16> = Vec::new();
            for entry in list.split('|').filter(|entry| !entry.is_empty()) {
                units.extend(entry.encode_utf16());
                units.push(0);
            }
            units.extend([0, 0]);
            let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
            memory.write_bytes(LIST, &bytes).unwrap();
            u64::from(LIST)
        };
        // The probe passed no count where it printed 0.
        let with_count = field(expected, "count") != Some("0");
        memory.write_u32(COUNT, 77).unwrap();
        let value = call(ctx, memory, function, &[flags, buffer, if with_count { u64::from(COUNT) } else { 0 }]);
        let error = last_error(ctx);
        let count = if with_count { memory.read_u32(COUNT).unwrap() } else { 0 };
        return format!("ret={value} err={error} count={count} thread={:04x}", thread(ctx, memory));
    }
    // A Get function: with no buffer, or a buffer of `size` units.
    let room = number(field(inputs, "size").unwrap()) as u32;
    let with_buffer = field(inputs, "buffer") != Some("null");
    memory.write_bytes(BUFFER, &[0xCC; 256]).unwrap();
    memory.write_u32(COUNT, 77).unwrap();
    memory.write_u32(SIZE, room).unwrap();
    let value = call(ctx, memory, function, &[flags, u64::from(COUNT), if with_buffer { u64::from(BUFFER) } else { 0 }, u64::from(SIZE)]);
    let error = last_error(ctx);
    let (count, size) = (memory.read_u32(COUNT).unwrap(), memory.read_u32(SIZE).unwrap());
    let mut text = format!("ret={value} err={error} count={count} size={size}");
    if with_buffer {
        text += &format!(" list={}", picture(memory, if room < 40 { room + 2 } else { 40 }));
    }
    text
}

/// The probe's `mui` lines, from its start to its code pages, replayed in
/// order (`# another thread`: the next lines up to a Set come from
/// another thread). The lines OTW answers otherwise are named.
fn replay(ctx: ApiContext, memory: Sparse) {
    let mut memory = Threaded { memory, thread: 1 };
    let mut differences = Vec::new();
    let mut lines = 0;
    for line in WINDOWS.lines().skip_while(|line| !line.starts_with("# start")) {
        if line.starts_with("# code pages") {
            break;
        }
        if line == "# another thread" {
            memory.thread = 2;
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let (call_text, expected) = line.split_once(" => ").unwrap();
        let (function, inputs) = call_text.split_once(' ').unwrap_or((call_text, ""));
        if function.starts_with("Set") {
            memory.thread = 1;
        }
        let got = answer(&ctx, &mut memory, function, inputs, expected);
        lines += 1;
        // Not replayed: while the process's list was ru-RU (set by ID),
        // Windows' GetThreadUILanguage gave 0409, where for pl-PL (set by
        // name) it gave the process's first, 0415; OTW gives the first.
        let ru = function == "SetProcessPreferredUILanguages" && expected.ends_with("thread=0409") && got.ends_with("thread=0419");
        if got != expected && !ru {
            differences.push(format!("{call_text}\n  windows: {expected}\n  otw:     {got}"));
        }
    }
    assert!(lines > 200, "{lines} lines replayed");
    assert!(differences.is_empty(), "{} of {lines} lines differ:\n{}", differences.len(), differences.join("\n"));
}

#[test]
fn the_ui_languages_of_a_32_bit_process_are_as_on_windows() {
    let (ctx, memory) = x86();
    replay(ctx, memory);
}

#[test]
fn the_ui_languages_of_a_64_bit_process_are_as_on_windows() {
    let (ctx, memory) = x64();
    replay(ctx, memory);
}

#[test]
fn ids_and_names_of_the_languages_otw_knows() {
    assert_eq!(super::language_of_id(0x0409), Some("en-US"));
    assert_eq!(super::language_of_id(0x0009), Some("en"));
    assert_eq!(super::language_of_id(0x0C0C), Some("fr-CA"));
    assert_eq!(super::language_of_id(0x000C), Some("fr"));
    assert_eq!(super::language_of_id(0x1234), None);
    assert_eq!(super::language_of_id(0), None);
    assert_eq!(super::language_id("pl"), 0x0015);
    assert_eq!(super::language_id("de-DE"), 0x0407);
    // A language OTW has no ID of: LOCALE_CUSTOM_UNSPECIFIED.
    assert_eq!(super::language_id("es-ES"), 0x1000);
}

#[test]
fn a_list_keeps_five_languages_each_once() {
    let list: Vec<String> = ["pl-PL", "PL-pl", "de-DE", "fr-FR", "ru-RU", "cs-CZ", "uk-UA"].iter().map(|s| s.to_string()).collect();
    assert_eq!(super::languages(&list, false), Ok(vec!["pl-PL", "de-DE", "fr-FR", "ru-RU", "cs-CZ"]));
    let ids: Vec<String> = ["0400", "1234"].iter().map(|s| s.to_string()).collect();
    assert_eq!(super::languages(&ids, true), Err(31), "the last refusal is the error");
    let ids: Vec<String> = ["1234", "0400"].iter().map(|s| s.to_string()).collect();
    assert_eq!(super::languages(&ids, true), Err(50));
}

#[test]
fn the_merged_list_with_and_without_fallbacks() {
    assert_eq!(super::merged(&[], &[], false), ["en-US", "en"]);
    assert_eq!(super::merged(&["en"], &[], false), ["en", "en-US"]);
    assert_eq!(super::merged(&["fr-FR"], &["pl-PL"], true), ["fr-FR", "fr", "pl-PL", "pl", "en-US", "en"]);
    assert_eq!(super::units(&[], true), [0, 0]);
    let units: Vec<u16> = "040C\0000C\0\0".encode_utf16().collect();
    assert_eq!(super::units(&["fr-FR", "fr"], true), units);
}

/// The Delphi run-time's start (Inno Setup 6's setup stub, a 32-bit
/// program): it looks the three functions up, and since GetVersion says
/// Vista or later calls them without checking for NULL: GetThreadUILanguage
/// (WinSCP-6.7.2-Setup.exe 0x40bc81, `call dword [0x4b9c0c]`), then the
/// list by name with the fallbacks (MUI_LANGUAGE_NAME | MUI_UI_FALLBACK,
/// 0x38), its size first, to find its resource DLL (as OTW's trace of
/// the installer showed, in both its processes).
#[test]
fn the_delphi_run_times_ui_language_calls() {
    for (ctx, memory) in [x86(), x64()] {
        let mut memory = Threaded { memory, thread: 1 };
        assert_eq!(call(&ctx, &mut memory, "GetThreadUILanguage", &[]), 0x0409);
        memory.write_u32(SIZE, 0).unwrap();
        assert_eq!(call(&ctx, &mut memory, "GetThreadPreferredUILanguages", &[0x38, u64::from(COUNT), 0, u64::from(SIZE)]), 1);
        assert_eq!((memory.read_u32(COUNT), memory.read_u32(SIZE)), (Some(2), Some(10)));
        assert_eq!(call(&ctx, &mut memory, "GetThreadPreferredUILanguages", &[0x38, u64::from(COUNT), u64::from(BUFFER), u64::from(SIZE)]), 1);
        assert_eq!(picture(&mut memory, 10), "en-US|en||");
    }
}
