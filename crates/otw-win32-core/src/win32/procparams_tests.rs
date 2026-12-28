//! A process's RTL_USER_PROCESS_PARAMETERS and FastPebLock against what
//! Windows Server 2025 gives (#1999; `peb1999.c`, notes/peb1999.md, the
//! 32- and 64-bit outputs in testdata).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
#[allow(unused_imports)]
use crate::win32::GuestMemory as _;

const X86: &str = include_str!("testdata/peb1999-x86-windows.txt");
const X64: &str = include_str!("testdata/peb1999-x64-windows.txt");

fn windows(x64: bool) -> &'static str {
    if x64 { X64 } else { X86 }
}

/// The `nth` (0-based) line starting with `prefix`.
fn line(text: &'static str, prefix: &str, nth: usize) -> &'static str {
    text.lines().filter(|l| l.starts_with(prefix)).nth(nth).unwrap_or_else(|| panic!("no line {prefix} #{nth}"))
}

/// `key=VALUE` (hex with 0x, else decimal) in a line.
fn number(line: &str, key: &str) -> u64 {
    let start = line.find(&format!("{key}=")).unwrap_or_else(|| panic!("{key} not in {line}")) + key.len() + 1;
    let value: String = line[start..].chars().take_while(|c| c.is_ascii_hexdigit() || *c == 'x' || *c == '-').collect();
    match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).unwrap(),
        None => value.parse::<i64>().unwrap() as u64,
    }
}

/// `NAME=params+0xOFF..+0xMAX` of the "strings in params order" line.
fn placed(line: &str, name: &str) -> (u32, u32) {
    let start = line.find(&format!(" {name}=params+0x")).unwrap() + name.len() + 11;
    let rest = &line[start..];
    let (offset, rest) = rest.split_once("..+0x").unwrap();
    let maximum: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
    (u32::from_str_radix(offset, 16).unwrap(), u32::from_str_radix(&maximum, 16).unwrap())
}

/// The text="..." of a line, unescaped.
fn text(line: &str) -> Vec<u16> {
    let start = line.find("text=\"").unwrap() + 6;
    let quoted = &line[start..line.len() - 1];
    quoted.replace("\\\\", "\\").replace("\\\"", "\"").encode_utf16().collect()
}

fn u16_at(bytes: &[u8], at: u32) -> u16 {
    u16::from_le_bytes([bytes[at as usize], bytes[at as usize + 1]])
}

fn u32_at(bytes: &[u8], at: u32) -> u32 {
    u32::from_le_bytes(bytes[at as usize..at as usize + 4].try_into().unwrap())
}

fn ptr_at(bytes: &[u8], layout: Layout, at: u32) -> u64 {
    let mut word = [0u8; 8];
    word[..layout.ptr() as usize].copy_from_slice(&bytes[at as usize..(at + layout.ptr()) as usize]);
    u64::from_le_bytes(word)
}

/// The second child's values (started with no STARTUPINFO fields), its
/// environment as many bytes as Windows' was.
fn child_values(x64: bool) -> Values {
    let w = windows(x64);
    let environment_bytes = number(line(w, "Environment: env", 3), "bytes") as usize;
    let mut environment = vec![u16::from(b'A'); environment_bytes / 2];
    environment[environment_bytes / 2 - 2] = 0;
    environment[environment_bytes / 2 - 1] = 0;
    Values {
        image_path: text(line(w, "ImagePathName: ", 2)),
        command_line: text(line(w, "CommandLine: ", 2)),
        current_dir: text(line(w, "CurrentDirectory.DosPath: ", 7)),
        window_title: text(line(w, "WindowTitle: ", 2)),
        desktop: text(line(w, "DesktopInfo: ", 2)),
        environment,
        ..Values::default()
    }
}

#[test]
fn the_blocks_header_is_windows_size_and_its_strings_follow_the_creators_cwd_buffer() {
    for x64 in [false, true] {
        let w = windows(x64);
        let layout = Layout { x64 };
        assert_eq!(u64::from(layout.header()), number(line(w, "sizeof(PARAMS)", 0), "sizeof(PARAMS)"), "x64 {x64}");
        let strings = line(w, "strings in params order", 0);
        assert_eq!(placed(strings, "ImagePathName").0, layout.header() + CWD_BUFFER, "x64 {x64}");
    }
}

#[test]
fn a_childs_block_lays_its_strings_lengths_and_flags_out_as_windows() {
    for x64 in [false, true] {
        let w = windows(x64);
        let layout = Layout { x64 };
        let values = child_values(x64);
        let base = 0x0050_0000u64;
        let (bytes, environment_at) = block(layout, base, 0x0060_0000, 0x9C, &values);
        let strings = line(w, "strings in params order", 2);
        for (name, field) in [
            ("ImagePathName", layout.image_path()),
            ("CommandLine", layout.command_line()),
            ("WindowTitle", layout.window_title()),
            ("DesktopInfo", layout.desktop_info()),
            ("ShellInfo", layout.shell_info()),
        ] {
            let (offset, maximum) = placed(strings, name);
            assert_eq!(ptr_at(&bytes, layout, field + layout.ptr()), base + u64::from(offset), "{name} x64 {x64}");
            assert_eq!(u32::from(u16_at(&bytes, field + 2)), maximum, "{name}'s MaximumLength x64 {x64}");
            assert_eq!(u32::from(u16_at(&bytes, field)), maximum - 2, "{name}'s Length x64 {x64}");
            assert_eq!(u16_at(&bytes, offset + maximum - 2), 0, "{name} ends with a NUL");
        }
        // Length and MaximumLength: a 32-bit block counts its environment.
        let sizes = line(w, "MaximumLength=0x", 2);
        assert_eq!(u64::from(u32_at(&bytes, 0)), number(sizes, "MaximumLength"), "x64 {x64}");
        assert_eq!(u64::from(u32_at(&bytes, 4)), number(sizes, "Length"), "x64 {x64}");
        assert_eq!(u64::from(u32_at(&bytes, 8)), number(sizes, "Flags"));
        // The environment in the block, its size.
        let environment = line(w, "Environment: env", 3);
        assert_eq!(ptr_at(&bytes, layout, layout.environment()), base + u64::from(environment_at));
        assert_eq!(ptr_at(&bytes, layout, layout.environment_size()), number(environment, "EnvironmentSize"));
        assert_eq!(ptr_at(&bytes, layout, layout.environment_version()), number(environment, "EnvironmentVersion"));
        // The current directory: in the FAST_CWD, MAX_PATH characters.
        let cwd = line(w, "CurrentDirectory.DosPath: ", 7);
        assert_eq!(u64::from(u16_at(&bytes, layout.dos_path())), number(cwd, "Length"));
        assert_eq!(u64::from(u16_at(&bytes, layout.dos_path() + 2)), number(cwd, "MaximumLength"));
        assert_eq!(ptr_at(&bytes, layout, layout.dos_path() + layout.ptr()), 0x0060_0000 + u64::from(layout.fast_cwd()[5]));
        assert_eq!(ptr_at(&bytes, layout, layout.cwd_handle()), 0x9C);
        // No STARTUPINFO fields, no DLL path or runtime data.
        let window = line(w, "StartingX=", 2);
        assert_eq!(u64::from(u32_at(&bytes, layout.window_flags())), number(window, "WindowFlags"));
        assert_eq!(u64::from(u32_at(&bytes, layout.show_window_flags())), number(window, "ShowWindowFlags"));
        assert_eq!(ptr_at(&bytes, layout, layout.dll_path() + layout.ptr()), 0, "DllPath NULL");
        assert_eq!(ptr_at(&bytes, layout, layout.runtime_data() + layout.ptr()), 0, "RuntimeData NULL");
        assert_eq!(line(w, "DllPath: ", 2), "DllPath: Length=0 MaximumLength=0 Buffer=NULL");
    }
}

#[test]
fn the_current_directory_lies_in_a_fast_cwd_shaped_as_windows() {
    // Cygwin's fallback writes the handle at Buffer - 0x18 + 4 (32-bit)
    // and reads Path.MaximumLength at Buffer - 10: the words before
    // Windows' buffer, as `before-buffer-u16` prints them from -0x30.
    for x64 in [false, true] {
        let w = windows(x64);
        let layout = Layout { x64 };
        let words: Vec<u16> = line(w, "before-buffer-u16:", 2).split_whitespace().skip(1).map(|v| u16::from_str_radix(v, 16).unwrap()).collect();
        let at_back = |back: u32| words[((0x30 - back) / 2) as usize];
        let path = text(line(w, "CurrentDirectory.DosPath: ", 2));
        let handle = if x64 { u64::from(at_back(0x28)) } else { u64::from(at_back(0x14)) };
        let at = 0x0070_0000u64;
        let bytes = fast_cwd(layout, at, handle, &path);
        let [count, directory, _, string, characteristics, buffer] = layout.fast_cwd();
        let back = |field: u32| buffer - field;
        assert_eq!(u32::from(at_back(back(count))), u32_at(&bytes, count), "ReferenceCount x64 {x64}");
        assert_eq!(ptr_at(&bytes, layout, directory), handle);
        assert_eq!(u16_at(&bytes, string), at_back(back(string)), "Path.Length x64 {x64}");
        assert_eq!(u16_at(&bytes, string + 2), at_back(back(string) - 2), "Path.MaximumLength x64 {x64}");
        assert_eq!(u16_at(&bytes, string), path.len() as u16 * 2);
        assert_eq!(ptr_at(&bytes, layout, string + layout.ptr()), at + u64::from(buffer), "Path.Buffer is the Buffer");
        assert_eq!(u32_at(&bytes, characteristics), u32::from(at_back(back(characteristics))) | u32::from(at_back(back(characteristics) - 2)) << 16);
        assert_eq!(&bytes[buffer as usize..buffer as usize + path.len() * 2], &units_bytes(&path)[..]);
        // The path keeps its trailing backslash.
        assert_eq!(path.last(), Some(&u16::from(b'\\')));
    }
}

#[test]
fn fast_peb_lock_is_a_critical_section_nobody_holds_as_windows() {
    for x64 in [false, true] {
        let measured = line(windows(x64), "peb.FastPebLock:", 0);
        assert!(measured.contains("DebugInfo=-1 LockCount=-1 RecursionCount=0 OwningThread=NULL LockSemaphore=NULL"), "{measured}");
        let layout = Layout { x64 };
        let bytes = fast_peb_lock(layout);
        let p = layout.ptr();
        assert_eq!(ptr_at(&bytes, layout, 0), if x64 { u64::MAX } else { u64::from(u32::MAX) }, "DebugInfo -1");
        assert_eq!(u32_at(&bytes, p) as i32, -1, "LockCount");
        assert_eq!(u32_at(&bytes, p + 4), 0, "RecursionCount");
        assert_eq!(ptr_at(&bytes, layout, p + 8), 0, "OwningThread");
        assert_eq!(ptr_at(&bytes, layout, 2 * p + 8), 0, "LockSemaphore");
        assert_eq!(ptr_at(&bytes, layout, 3 * p + 8), number(measured, "SpinCount"));
    }
}

#[test]
fn paths_keep_their_trailing_backslash() {
    assert_eq!(String::from_utf16_lossy(&with_backslash("C:\\Windows")), "C:\\Windows\\");
    assert_eq!(String::from_utf16_lossy(&with_backslash("C:\\")), "C:\\");
}

/// A starting process of either width, a drive C: of its own, its PEB
/// at PEB in the TEB.
struct Process {
    ctx: ApiContext,
    memory: Sparse,
    x64: bool,
    _drive: crate::win32::crt::TestDir,
}

const PEB: u32 = 0x7FFD_E000;
const ARG: u32 = 0x0001_0000;
const ARG2: u32 = 0x0001_4000;

impl Process {
    fn new(tag: &str, x64: bool) -> Self {
        let drive = crate::win32::crt::TestDir::drive(&format!("procparams-{tag}-{}", if x64 { 64 } else { 32 }));
        std::fs::create_dir_all(drive.join("Work").join("Sub")).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().needs_nt = true;
        let mut memory = Sparse::new(if x64 { 8 } else { 4 });
        let tib = memory.current_tib();
        if x64 {
            memory.write_u64(tib + 0x60, u64::from(PEB)).unwrap();
        } else {
            memory.write_u32(tib + 0x30, PEB).unwrap();
        }
        Self { ctx, memory, x64, _drive: drive }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = crate::kernel::pe::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn wide(&mut self, va: u32, text: &str) -> u32 {
        crate::win32::unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
        va
    }

    fn layout(&self) -> Layout {
        Layout { x64: self.x64 }
    }

    fn ptr(&mut self, va: u32) -> u32 {
        self.memory.read_ptr(va).unwrap() as u32
    }

    fn block(&mut self) -> u32 {
        self.ptr(PEB + peb_offsets(self.x64).0)
    }

    /// CurrentDirectory: its text, its Buffer, its Handle.
    fn cwd(&mut self) -> (String, u32, u32) {
        let (block, layout) = (self.block(), self.layout());
        let length = u32::from(u16::from_le_bytes(self.memory.read_bytes(block + layout.dos_path(), 2).unwrap().try_into().unwrap()));
        let buffer = self.ptr(block + layout.dos_path() + layout.ptr());
        let bytes = self.memory.read_bytes(buffer, length as usize).unwrap();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        (String::from_utf16_lossy(&units), buffer, self.ptr(block + layout.cwd_handle()))
    }
}

#[test]
fn a_starting_process_gets_its_parameters_and_fast_peb_lock() {
    for x64 in [false, true] {
        let mut p = Process::new("start", x64);
        install(&p.ctx, &mut p.memory);
        let layout = p.layout();
        let block = p.block();
        assert_ne!(block, 0, "x64 {x64}");
        let lock = p.ptr(PEB + peb_offsets(x64).1);
        assert_ne!(lock, 0, "FastPebLock");
        assert_eq!(p.memory.read_bytes(lock, fast_peb_lock(layout).len()).unwrap(), fast_peb_lock(layout));
        assert_eq!(p.memory.read_u32(block + 8), Some(FLAGS));
        let (text, buffer, handle) = p.cwd();
        assert_eq!(text, "C:\\");
        assert_ne!(handle, 0, "the folder's handle");
        // The FAST_CWD around the buffer: its count, the same handle.
        let fast = buffer - layout.fast_cwd()[5];
        assert_eq!(p.memory.read_u32(fast), Some(1));
        assert_eq!(p.ptr(fast + layout.fast_cwd()[1]), handle);
        // Its standard handles are GetStdHandle's.
        for (index, which) in [-10i32, -11, -12].into_iter().enumerate() {
            let expected = p.call("GetStdHandle", &[which as u32]);
            assert_eq!(p.ptr(block + layout.std(index)), expected, "standard handle {index}");
        }
        // The environment block holds the process's variables.
        let environment = p.ptr(block + layout.environment());
        let size = p.ptr(block + layout.environment_size());
        assert!(size >= 4);
        assert_eq!(p.memory.read_bytes(environment + size - 4, 4).unwrap(), vec![0; 4], "ends with two NULs");
    }
}

#[test]
fn set_current_directory_makes_a_new_fast_cwd_and_closes_the_old_handle() {
    for x64 in [false, true] {
        let mut p = Process::new("cwd", x64);
        install(&p.ctx, &mut p.memory);
        let (_, old_buffer, old_handle) = p.cwd();
        let folder = p.wide(ARG, "C:\\Work\\Sub");
        assert_eq!(p.call("SetCurrentDirectoryW", &[folder]), 1);
        let (text, buffer, handle) = p.cwd();
        assert_eq!(text, "C:\\Work\\Sub\\", "x64 {x64}");
        assert_ne!(buffer, old_buffer, "a new FAST_CWD");
        assert_ne!(handle, old_handle);
        assert_eq!(p.call("GetHandleInformation", &[old_handle, ARG2]), 0, "the old handle is closed");
        let fast = buffer - p.layout().fast_cwd()[5];
        assert_eq!(p.ptr(fast + p.layout().fast_cwd()[1]), handle);
        // A trailing backslash given: one kept.
        let again = p.wide(ARG, "C:\\Work\\");
        assert_eq!(p.call("SetCurrentDirectoryW", &[again]), 1);
        assert_eq!(p.cwd().0, "C:\\Work\\");
        // A failed change leaves it.
        let missing = p.wide(ARG, "C:\\Missing");
        assert_eq!(p.call("SetCurrentDirectoryW", &[missing]), 0);
        assert_eq!(p.cwd().0, "C:\\Work\\");
    }
}

#[test]
fn set_std_handle_and_set_environment_variable_change_the_block() {
    for x64 in [false, true] {
        let mut p = Process::new("std", x64);
        install(&p.ctx, &mut p.memory);
        let (block, layout) = (p.block(), p.layout());
        assert_eq!(p.call("SetStdHandle", &[-12i32 as u32, 0x1234]), 1);
        assert_eq!(p.ptr(block + layout.std(2)), 0x1234);
        assert_eq!(p.call("SetStdHandle", &[-12i32 as u32, 0]), 1);
        assert_eq!(p.ptr(block + layout.std(2)), 0, "NULL: none");
        let (environment, version) = (p.ptr(block + layout.environment()), p.ptr(block + layout.environment_version()));
        let (name, value) = (p.wide(ARG, "OTW_PROBE_1999"), p.wide(ARG2, "x"));
        assert_eq!(p.call("SetEnvironmentVariableW", &[name, value]), 1);
        let moved = p.ptr(block + layout.environment());
        assert_ne!(moved, environment, "a new block");
        assert_eq!(p.ptr(block + layout.environment_version()), version + 1);
        let size = p.ptr(block + layout.environment_size());
        let bytes = p.memory.read_bytes(moved, size as usize).unwrap();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert!(String::from_utf16_lossy(&units).split('\0').any(|entry| entry == "OTW_PROBE_1999=x"), "x64 {x64}");
    }
}

/// `ctrl2404.c pgid` (#2404): where a process finds the group it is in,
/// and that a child's is its parent's unless it leads one of its own.
#[test]
fn the_process_group_is_where_windows_keeps_it_and_a_childs_is_its_parents() {
    let kept = include_str!("testdata/ctrl2404-windows.txt");
    let offsets: Vec<u32> = kept
        .lines()
        .filter_map(|line| line.strip_prefix("pgid the group id is at ")?.strip_suffix(" of the process parameters"))
        .map(|hex| u32::from_str_radix(hex, 16).unwrap())
        .collect();
    // The x64 build's line, then the x86 one's.
    assert_eq!(offsets.len(), 2);
    for (x64, offset) in [(true, offsets[0]), (false, offsets[1])] {
        assert_eq!(Layout { x64 }.process_group_id(), offset, "x64 {x64}");
        let pid = |parent: u32| crate::win32::kobj::with(|k| k.new_pid(parent, false));
        let first = pid(0);
        let (child, leader) = (pid(first), pid(first));
        let member = pid(leader);
        crate::win32::console::child_created(first, child, 0, false, None);
        crate::win32::console::child_created(first, leader, 0x200, false, None);
        crate::win32::console::child_created(leader, member, 0, false, None);
        // (The first process leads its own group here.)
        // (One process's memory, its parameters made anew as each.)
        let mut p = Process::new("group", x64);
        for (process, group) in [(first, first), (child, first), (leader, leader), (member, leader)] {
            p.ctx.shared.borrow_mut().pid = process;
            install(&p.ctx, &mut p.memory);
            let block = p.block();
            assert_eq!(p.memory.read_u32(block + offset), Some(group), "x64 {x64}");
        }
        for process in [member, leader, child, first] {
            crate::win32::console::process_ended(process);
        }
    }
}
