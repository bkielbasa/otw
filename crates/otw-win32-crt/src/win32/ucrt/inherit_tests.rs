//! The C runtime's descriptors handed to a child in STARTUPINFO's
//! lpReserved2 (#2145), as Windows hands and takes them (`crt2145.c`,
//! Server 2025 and 2022, x64 and x86, `notes/crt2145.md`): the block's
//! layout and flags a parent's table makes, and a child that writes to
//! the descriptor numbers its parent gave it, started through OTW's
//! `_spawnl` and through CreateProcessW with a block made by hand.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::rc::Rc;

use super::inherit::{self, Slot};
use super::fd_of;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{kobj, ApiContext, GuestMemory, LaunchOptions, Launcher, LauncherSlot};

const O_WRONLY: u64 = 0x1;
const O_RDWR: u64 = 0x2;
const O_APPEND: u64 = 0x8;
const O_NOINHERIT: u64 = 0x80;
const O_CREAT: u64 = 0x100;
const O_TRUNC: u64 = 0x200;
const O_TEXT: u64 = 0x4000;
const O_BINARY: u64 = 0x8000;
const O_U16TEXT: u64 = 0x20000;
const P_WAIT: u64 = 0;

const CHILD: u32 = 0x1000;
const FDS: u32 = 0x1100;
const NAME: u32 = 0x1200;
const BUF: u32 = 0x2000;
const STARTUP: u32 = 0x3000;
const PROCESS: u32 = 0x3200;
const BLOCK: u32 = 0x3400;
const INFO: u32 = 0x3800;

/// A program the tests start: Rust code standing in for one.
type Program = fn(&ApiContext, &mut Sparse) -> u32;

/// Runs each child as `program`, of the parent's width, to its end on a
/// host thread of its own before CreateProcess returns (a panic there is
/// the test's).
struct Children {
    program: Program,
    x64: bool,
}

impl Launcher for Children {
    fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: LaunchOptions) -> Result<u32, String> {
        let mut child = crate::win32::spawn::prepare(parent, path, command_line, directory, options, false);
        let pid = child.pid;
        let (program, x64) = (self.program, self.x64);
        std::thread::spawn(move || {
            let ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
            ctx.shared.borrow_mut().x64 = x64;
            let mut memory = Sparse::new(if x64 { 8 } else { 4 });
            let code = program(&ctx, &mut memory);
            crate::win32::spawn::ended(&ctx.shared, code);
        })
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        Ok(pid)
    }
}

/// A parent of `x64`'s width on a drive with `C:\CHILD.EXE`, whose
/// children are `program`.
fn parent(program: Program, x64: bool) -> (ApiContext, Sparse) {
    let root = crate::win32::crt::TestDir::drive(&format!("inherit-{:?}", std::thread::current().id())).kept();
    std::fs::write(root.join("CHILD.EXE"), b"MZ").unwrap();
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.x64 = x64;
        shared.launcher = LauncherSlot(Some(Rc::new(Children { program, x64 })));
    }
    let mut memory = Sparse::new(if x64 { 8 } else { 4 });
    memory.write_bytes(CHILD, b"C:\\CHILD.EXE\0").unwrap();
    (ctx, memory)
}

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let count = crate::win32::ucrt::arg_count(name).unwrap();
    let mut all = args.to_vec();
    all.resize(all.len().max(count), 0);
    crate::win32::ucrt::call(ctx, memory, name, &all).unwrap().wide.unwrap()
}

fn pipe(ctx: &ApiContext, memory: &mut Sparse, textmode: u64) -> [u64; 2] {
    assert_eq!(call(ctx, memory, "_pipe", &[u64::from(FDS), 4096, textmode]), 0);
    [u64::from(memory.read_u32(FDS).unwrap()), u64::from(memory.read_u32(FDS + 4).unwrap())]
}

fn open(ctx: &ApiContext, memory: &mut Sparse, name: &str, flags: u64) -> u64 {
    memory.write_bytes(NAME, format!("{name}\0").as_bytes()).unwrap();
    call(ctx, memory, "_open", &[u64::from(NAME), flags, 0x180])
}

fn handle_of(ctx: &ApiContext, memory: &mut Sparse, fd: u64) -> u32 {
    call(ctx, memory, "_get_osfhandle", &[fd]) as u32
}

/// What a pipe's read end `fd` holds.
fn drain(ctx: &ApiContext, memory: &mut Sparse, fd: u64) -> Vec<u8> {
    let got = call(ctx, memory, "_read", &[fd, u64::from(BUF), 256]) as usize;
    memory.read_bytes(BUF, got).unwrap()
}

fn write(ctx: &ApiContext, memory: &mut Sparse, fd: u64, text: &[u8]) -> u64 {
    memory.write_bytes(BUF, text).unwrap();
    call(ctx, memory, "_write", &[fd, u64::from(BUF), text.len() as u64])
}

// ── The block ───────────────────────────────────────────────────────────

#[test]
fn the_block_is_a_count_the_flags_then_the_handles_unaligned() {
    for width in [8, 4] {
        let slots = [Slot { flags: 0x89, handle: 0x844 }, Slot::NONE, Slot { flags: 0x09, handle: 0xD8 }];
        let block = inherit::encode(&slots, width);
        assert_eq!(block.len(), 4 + 3 * (1 + width));
        assert_eq!(block[..7], [3, 0, 0, 0, 0x89, 0, 0x09]);
        assert_eq!(block[7..9], [0x44, 0x08]);
        // A slot with nothing: -1 at the width.
        assert!(block[7 + width..7 + 2 * width].iter().all(|&b| b == 0xFF));
        assert_eq!(inherit::decode(&block, width), slots);
    }
}

#[test]
fn a_count_beyond_the_block_takes_the_slots_it_holds() {
    // Measured (x64): a block of 8 slots whose count says 40. The
    // handles begin after 40 flags; the child took 1 and 2 as 0xEC and 3
    // as 0xF0.
    let mut block = vec![0x28, 0, 0, 0, 0x00, 0x81, 0x01, 0x09, 0x81, 0x01, 0x00, 0x21];
    for handle in [u64::MAX, 0xDC, u64::MAX, 0xDC, 0xE8, 0xEC, 0xEC, 0xF0] {
        block.extend_from_slice(&handle.to_le_bytes());
    }
    let slots = inherit::decode(&block, 8);
    assert_eq!(
        slots,
        [
            Slot { flags: 0x00, handle: 0xE8 },
            Slot { flags: 0x81, handle: 0xEC },
            Slot { flags: 0x01, handle: 0xEC },
            Slot { flags: 0x09, handle: 0xF0 },
        ]
    );
    assert!(inherit::decode(&[1, 0], 8).is_empty());
    assert!(inherit::decode(&(-1i32).to_le_bytes(), 8).is_empty());
    let mut at_limit = 8192i32.to_le_bytes().to_vec();
    at_limit.resize(65535, 0x01);
    assert!(inherit::decode(&at_limit, 8).is_empty(), "count 8192 is refused, not clamped");
}

/// The parent's table of `crt2145.c` and the flags Windows handed its
/// child for descriptors 3 to 15, with the block's size.
fn parents_table(x64: bool) {
    let (ctx, mut m) = parent(|_, _| 0, x64);
    assert_eq!(pipe(&ctx, &mut m, O_BINARY), [3, 4]);
    assert_eq!(pipe(&ctx, &mut m, O_TEXT | O_NOINHERIT), [5, 6]);
    assert_eq!(open(&ctx, &mut m, "t.txt", O_CREAT | O_TRUNC | O_RDWR | O_TEXT), 7);
    assert_eq!(open(&ctx, &mut m, "b.bin", O_CREAT | O_TRUNC | O_RDWR | O_BINARY), 8);
    assert_eq!(open(&ctx, &mut m, "a.txt", O_CREAT | O_TRUNC | O_WRONLY | O_APPEND | O_BINARY), 9);
    assert_eq!(open(&ctx, &mut m, "n.txt", O_CREAT | O_TRUNC | O_RDWR | O_NOINHERIT), 10);
    assert_eq!(open(&ctx, &mut m, "NUL", O_WRONLY), 11);
    assert_eq!(open(&ctx, &mut m, "w.txt", O_CREAT | O_TRUNC | O_RDWR | O_U16TEXT), 12);
    assert_eq!(call(&ctx, &mut m, "_dup2", &[8, 14]), 0);
    let width = if x64 { 8 } else { 4 };
    let block = inherit::block_of(&ctx, &m, false);
    assert_eq!(block.len(), 4 + 64 * (1 + width), "a table of 64");
    let slots = inherit::decode(&block, width);
    let flags: Vec<u8> = slots[3..16].iter().map(|slot| slot.flags).collect();
    assert_eq!(flags, [0x09, 0x09, 0x00, 0x00, 0x81, 0x01, 0x21, 0x00, 0xC1, 0x81, 0x00, 0x01, 0x00]);
    for fd in [5, 6, 10, 13, 15, 63] {
        assert_eq!(slots[fd], Slot::NONE, "{fd}");
    }
    for fd in [3, 4, 7, 8, 9, 11, 12, 14] {
        assert_eq!(slots[fd].handle, u64::from(handle_of(&ctx, &mut m, fd as u64)), "{fd}");
    }
    // `_P_DETACH`'s: the same without the standard three.
    let detached = inherit::decode(&inherit::block_of(&ctx, &m, true), width);
    assert_eq!(detached[..3], [Slot::NONE; 3]);
    assert_eq!(detached[3..], slots[3..]);
}

#[test]
fn a_64_bit_parents_descriptors_make_the_block_windows_makes() {
    parents_table(true);
}

#[test]
fn a_32_bit_parents_descriptors_make_the_block_windows_makes() {
    parents_table(false);
}

// ── A child of `_spawnl` ────────────────────────────────────────────────

/// GIMP's plug-in: its parent's pipe is descriptor 4, binary; it writes
/// there what its parent reads. Its STARTUPINFO has the block.
fn plug_in(ctx: &ApiContext, m: &mut Sparse) -> u32 {
    let width = m.ptr_size() as usize;
    crate::win32::sync::write_startup_info(ctx, m, u64::from(INFO), true);
    let (size_at, block_at) = if width == 8 { (66, 72) } else { (50, 52) };
    let size = m.read_bytes(INFO + size_at, 2).unwrap();
    assert_eq!(usize::from(u16::from_le_bytes([size[0], size[1]])), 4 + 64 * (1 + width));
    let block = m.read_ptr(INFO + block_at).unwrap();
    assert_ne!(block, 0);
    let bytes = m.read_bytes(block as u32, 8).unwrap();
    assert_eq!((bytes[..4].to_vec(), bytes[7]), (vec![64, 0, 0, 0], 0x09), "64 slots, 3 a pipe");
    assert_eq!(call(ctx, m, "_setmode", &[4, O_BINARY]), O_BINARY);
    assert_eq!(write(ctx, m, 4, b"plug-in\n"), 8);
    // The parent's read end is here too; what it closed is closed.
    assert_ne!(handle_of(ctx, m, 3), u32::MAX);
    assert_eq!(handle_of(ctx, m, 5), u32::MAX);
    0
}

fn spawned_child_writes_to_its_parents_pipe(x64: bool) {
    let (ctx, mut m) = parent(plug_in, x64);
    assert_eq!(pipe(&ctx, &mut m, O_BINARY), [3, 4]);
    let result = call(&ctx, &mut m, "_spawnl", &[P_WAIT, u64::from(CHILD), u64::from(CHILD), 0]);
    assert_eq!(result, 0, "the child's exit code");
    assert_eq!(drain(&ctx, &mut m, 3), b"plug-in\n");
}

#[test]
fn a_64_bit_childs_writes_to_an_inherited_descriptor_reach_its_parent() {
    spawned_child_writes_to_its_parents_pipe(true);
}

#[test]
fn a_32_bit_childs_writes_to_an_inherited_descriptor_reach_its_parent() {
    spawned_child_writes_to_its_parents_pipe(false);
}

// ── A child given a block by hand (CreateProcessW) ──────────────────────

/// The child of the block `crt2145.c` makes by hand: 1 the pipe (text,
/// whatever its flags), 2 the standard error (its slot has no handle), 3
/// the pipe (binary), 4 a text file, 5 a binary one, 6 none (flags 0),
/// 7 a file appended to.
fn hand_made(ctx: &ApiContext, m: &mut Sparse) -> u32 {
    // 0 and 2 are the standard handles, not taken from the block.
    assert!(super::state(ctx, |s| !s.fds.contains_key(&0) && !s.fds.contains_key(&2)));
    assert_ne!(fd_of(ctx, 2), fd_of(ctx, 3));
    assert_eq!(handle_of(ctx, m, 1), handle_of(ctx, m, 3));
    assert_eq!(call(ctx, m, "_setmode", &[1, O_TEXT]), O_TEXT);
    assert_eq!(call(ctx, m, "_setmode", &[3, O_BINARY]), O_BINARY);
    assert_eq!(call(ctx, m, "_setmode", &[4, O_TEXT]), O_TEXT);
    assert_eq!(call(ctx, m, "_setmode", &[5, O_BINARY]), O_BINARY);
    assert_eq!(handle_of(ctx, m, 6), u32::MAX);
    assert_eq!(call(ctx, m, "_setmode", &[7, O_BINARY]), O_BINARY);
    assert!(super::state(ctx, |s| s.fd_text.get(&7).is_some_and(|t| t.flags & inherit::FAPPEND != 0)));
    assert_eq!(write(ctx, m, 1, b"child 1\n"), 8);
    assert_eq!(write(ctx, m, 3, b"child 3\n"), 8);
    0
}

fn child_takes_a_hand_made_block(x64: bool, stdout_flags: u8) {
    let (ctx, mut m) = parent(hand_made, x64);
    let [read, pipe_write] = pipe(&ctx, &mut m, O_BINARY);
    let text = open(&ctx, &mut m, "t.txt", O_CREAT | O_TRUNC | O_RDWR | O_TEXT);
    let binary = open(&ctx, &mut m, "b.bin", O_CREAT | O_TRUNC | O_RDWR | O_BINARY);
    let append = open(&ctx, &mut m, "a.txt", O_CREAT | O_TRUNC | O_WRONLY | O_APPEND | O_BINARY);
    let h = |m: &mut Sparse, fd: u64| u64::from(handle_of(&ctx, m, fd));
    let slots = [
        Slot::NONE,
        Slot { flags: stdout_flags, handle: h(&mut m, pipe_write) },
        Slot { flags: 0x01, handle: u64::MAX },
        Slot { flags: 0x09, handle: h(&mut m, pipe_write) },
        Slot { flags: 0x81, handle: h(&mut m, text) },
        Slot { flags: 0x01, handle: h(&mut m, binary) },
        Slot { flags: 0x00, handle: h(&mut m, binary) },
        Slot { flags: 0x21, handle: h(&mut m, append) },
    ];
    let width = if x64 { 8 } else { 4 };
    let block = inherit::encode(&slots, width);
    m.write_bytes(BLOCK, &block).unwrap();
    // STARTUPINFOW: cb, cbReserved2, lpReserved2.
    let (cb, size_at, block_at) = if x64 { (104u32, 66, 72) } else { (68, 50, 52) };
    m.write_bytes(STARTUP, &vec![0; cb as usize]).unwrap();
    m.write_u32(STARTUP, cb).unwrap();
    m.write_bytes(STARTUP + size_at, &(block.len() as u16).to_le_bytes()).unwrap();
    m.write_bytes(STARTUP + block_at, &u64::from(BLOCK).to_le_bytes()[..width]).unwrap();
    let name: Vec<u8> = "C:\\CHILD.EXE\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(NAME, &name).unwrap();
    let made = super::process::kernel(&ctx, &mut m, "CreateProcessW", &[NAME, 0, 0, 0, 1, 0, 0, 0, STARTUP, PROCESS]);
    assert_eq!(made, 1);
    // Standard output in text mode: its newline a CR LF.
    assert_eq!(drain(&ctx, &mut m, read), b"child 1\r\nchild 3\n");
}

#[test]
fn a_64_bit_child_takes_the_slots_windows_takes() {
    child_takes_a_hand_made_block(true, 0x81);
}

#[test]
fn a_32_bit_child_takes_the_slots_windows_takes() {
    child_takes_a_hand_made_block(false, 0x81);
}

#[test]
fn a_standard_descriptor_handed_in_binary_is_in_text_mode() {
    child_takes_a_hand_made_block(true, 0x01);
}

// ── `crt2874.c`: lpReserved2 counts at start-up (#2907) ─────────────────

const CRT2874: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2874-windows.txt");
const QUIET: u64 = 0x7_1000;

struct HandlerProbe {
    inner: Sparse,
    ran: u32,
}

impl GuestMemory for HandlerProbe {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.inner.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, _args: &[u64]) -> Option<u64> {
        if func == QUIET {
            self.ran += 1;
        }
        Some(0)
    }
}

fn import_call(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &str,
    args: &[u64],
) -> crate::win32::ApiOutcome {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let x64 = memory.ptr_size() == 8;
    let narrow: Vec<u32> = args.iter().map(|&v| v as u32).collect();
    let call_args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&narrow) };
    SystemCalls::call(ctx, memory, dll, &ImportName::ByName(name.into()), &call_args, 0)
        .unwrap_or_else(|| panic!("{dll}!{name} not handled"))
}

fn crt2874_size(name: &str, width: u16) -> (u16, bool) {
    match name {
        "none" | "std-handles" | "hop-std" => (0, false),
        "pointer-no-size" => (0, true),
        "two-bytes" => (2, true),
        "hop-countmax" => (16, true),
        name if name.ends_with("-alone") => (4, true),
        name if name.ends_with("-in16") => (16, true),
        name if name.ends_with("-in65535") => (65535, true),
        name if name.contains("fits") => (8 + 4 * width, true),
        other => panic!("{other}"),
    }
}

/// Replay `crt2874-windows.txt` against OTW's UCRT DLL (`ucrtbase.dll` /
/// `api-ms-win-crt-*`) in both 64-bit and 32-bit: counts >= 8192 and
/// negative counts end the child at start-up with `0xC0000409` in both
/// 16-byte and 65535-byte blocks; counts 0..=8191 run even in a 16-byte
/// block; `fits-inherited` adopts fd 3 while `fits-not-inherited` does
/// not; and non-UCRT children (`crt2874n`, NTDLL, MSVCRT) run on.
#[test]
fn ucrt_dll_matches_windows_on_crt2874_lpreserved2_blocks() {
    use crate::kernel::iat::IatEntry;
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::SystemCalls;
    use super::invalid::FAST_FAIL;

    let root = crate::win32::crt::TestDir::drive("crt2874-ucrt").kept();
    let fd3 = root.join("fd3.txt");
    std::fs::write(&fd3, b"").unwrap();

    for x64 in [true, false] {
        let width: u16 = if x64 { 8 } else { 4 };
        let parent_ctx = ApiContext::default();
        let file = {
            let mut shared = parent_ctx.shared.borrow_mut();
            shared.pid = kobj::with(|k| k.new_pid(0, false));
            shared.x64 = x64;
            shared.needs_nt = true;
            let handle = shared.alloc_kernel_handle().unwrap();
            shared.files.insert(handle, std::fs::File::options().read(true).write(true).open(&fd3).unwrap().into());
            shared.file_paths.insert(handle, b"C:\\fd3.txt".to_vec());
            shared.own_inheritable.insert(handle);
            handle
        };

        for line in CRT2874.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
            let fields: Vec<&str> = line.split(" | ").collect();
            let (case, hex, ucrt_expected) = (fields[0], fields[3], fields[6]);
            let (size, set) = crt2874_size(case, width);
            let mut inherit = matches!(case, "fits-inherited" | "std-handles" | "hop-fits" | "hop-countmax" | "hop-std");
            let use_std = matches!(case, "std-handles" | "hop-std");

            let mut bytes: Vec<u8> = match hex {
                "-" => Vec::new(),
                _ => (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect(),
            };
            bytes.resize(usize::from(size).max(16), 0);
            if case.contains("fits") {
                for slot in 0..3usize {
                    let at = 8 + slot * usize::from(width);
                    bytes[at..at + usize::from(width)].fill(0xFF);
                }
                let at = 8 + 3 * usize::from(width);
                bytes[at..at + usize::from(width)].copy_from_slice(&u64::from(file).to_le_bytes()[..usize::from(width)]);
            } else if case == "count8192-in65535" && 4 + 8192 + 4 * usize::from(width) <= bytes.len() {
                // Even when a 65535-byte block holds an open inherited
                // handle at slot 3, count 8192 adopts nothing and ends.
                inherit = true;
                bytes[4 + 3] = 0x01;
                let at = 4 + 8192 + 3 * usize::from(width);
                bytes[at..at + usize::from(width)].copy_from_slice(&u64::from(file).to_le_bytes()[..usize::from(width)]);
            }

            let (size_at, block_at, flags_at, std_at) = if x64 { (66, 72, 60, 80) } else { (50, 52, 44, 56) };
            let mut parent_mem = Sparse::new(u32::from(width));
            parent_mem.write_bytes(0x4000, &bytes).unwrap();
            parent_mem.write_bytes(0x2000 + size_at, &size.to_le_bytes()).unwrap();
            let ptr = if set { 0x4000u64 } else { 0 };
            parent_mem.write_bytes(0x2000 + block_at, &ptr.to_le_bytes()[..usize::from(width)]).unwrap();
            if use_std {
                parent_mem.write_u32(0x2000 + flags_at, 0x100).unwrap();
                let h = u64::from(file).to_le_bytes();
                parent_mem.write_bytes(0x2000 + std_at + u32::from(width), &h[..usize::from(width)]).unwrap();
                parent_mem.write_bytes(0x2000 + std_at + 2 * u32::from(width), &h[..usize::from(width)]).unwrap();
            }
            let options = crate::win32::sync::launch_options(
                &parent_ctx,
                &mut parent_mem,
                &[0, 0, 0, 0, u32::from(inherit), 0, 0, 0, 0x2000, 0],
                true,
            );

            let make_child = || {
                let mut child = crate::win32::spawn::prepare(&parent_ctx, b"C:\\crt2874d.exe", b"crt2874d.exe", b"C:\\", options.clone(), false);
                let ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
                {
                    let mut shared = ctx.shared.borrow_mut();
                    shared.x64 = x64;
                    shared.needs_nt = true;
                }
                let probe = HandlerProbe { inner: Sparse::new(u32::from(width)), ran: 0 };
                (ctx, probe)
            };

            match ucrt_expected {
                "varies" => continue,
                "-" => {
                    // `crt2874n.exe`: no UCRT DLL imported; starting and
                    // kernel32 / ntdll / msvcrt calls run without ending.
                    let (child, mut m) = make_child();
                    child.shared.borrow_mut().sysaddr.imports.push(IatEntry {
                        slot_va: 0x5000,
                        thunk_va: 0x6000,
                        dll: String::from("KERNEL32.dll"),
                        name: ImportName::ByName(String::from("GetStartupInfoW")),
                    });
                    m.inner.write_u32(0x5000, 0x6000).unwrap();
                    assert_eq!(SystemCalls::starting(&child, &mut m), None, "{case} x64={x64}");
                    assert_eq!(import_call(&child, &mut m, "KERNEL32.dll", "GetStartupInfoW", &[0x3000]).exit_code, None, "{case}");
                    m.inner.write_bytes(BUF, b"hi\0").unwrap();
                    assert_eq!(import_call(&child, &mut m, "ntdll.dll", "wcstol", &[u64::from(BUF), 0, 10]).exit_code, None, "{case}");
                    assert_eq!(import_call(&child, &mut m, "msvcrt.dll", "_get_osfhandle", &[3]).exit_code, None, "{case}");
                    // If the same process then calls the UCRT DLL on a
                    // broken block, UCRT's own start-up still ends it.
                    if case == "hop-countmax" {
                        let out = import_call(&child, &mut m, "ucrtbase.dll", "_get_osfhandle", &[3]);
                        assert_eq!(out.exit_code, Some(FAST_FAIL), "{case} x64={x64}: UCRT after MSVCRT");
                    }
                }
                "c0000409" => {
                    // 1. Loader start-up (`SystemCalls::starting`) for an
                    //    exe importing the UCRT API set ends before `main`.
                    let (pe_child, mut pe_m) = make_child();
                    pe_child.shared.borrow_mut().sysaddr.imports.push(IatEntry {
                        slot_va: 0x5000,
                        thunk_va: 0x6000,
                        dll: String::from("api-ms-win-crt-runtime-l1-1-0.dll"),
                        name: ImportName::ByName(String::from("_initterm_e")),
                    });
                    pe_m.inner.write_u32(0x5000, 0x6000).unwrap();
                    assert_eq!(SystemCalls::starting(&pe_child, &mut pe_m), Some(FAST_FAIL), "{case} x64={x64}: starting");

                    // 2. First UCRT call (`_initterm_e`, `malloc` fast path,
                    //    `_set_invalid_parameter_handler`, or `exit(0)`)
                    //    ends with 0xC0000409 and invokes no handler.
                    for (dll, first, args) in [
                        ("api-ms-win-crt-runtime-l1-1-0.dll", "_initterm_e", &[0u64, 0][..]),
                        ("ucrtbase.dll", "_set_invalid_parameter_handler", &[QUIET][..]),
                        ("ucrtbase.dll", "malloc", &[16][..]),
                        ("ucrtbase.dll", "exit", &[0][..]),
                    ] {
                        let (child, mut m) = make_child();
                        let out = import_call(&child, &mut m, dll, first, args);
                        assert_eq!(out.exit_code, Some(FAST_FAIL), "{case} x64={x64} {first}");
                        assert_eq!(m.ran, 0, "{case} x64={x64} {first}: handler must not run");
                        assert!(super::state(&child, |s| s.fds.is_empty()), "{case} x64={x64}: no descriptors adopted");
                    }

                    // 3. Direct `ucrt::call` / `ucrt::x86::call` also ends
                    //    with 0xC0000409.
                    let (direct, mut dm) = make_child();
                    let outcome = if x64 {
                        crate::win32::ucrt::call(&direct, &mut dm, "_set_invalid_parameter_handler", &[QUIET]).unwrap()
                    } else {
                        crate::win32::ucrt::x86::call(&direct, &mut dm, "_set_invalid_parameter_handler", &[QUIET as u32]).unwrap()
                    };
                    assert_eq!(outcome.exit_code, Some(FAST_FAIL), "{case} x64={x64}: direct call");
                }
                runs => {
                    let (child, mut m) = make_child();
                    child.shared.borrow_mut().sysaddr.imports.push(IatEntry {
                        slot_va: 0x5000,
                        thunk_va: 0x6000,
                        dll: String::from("api-ms-win-crt-runtime-l1-1-0.dll"),
                        name: ImportName::ByName(String::from("_initterm_e")),
                    });
                    m.inner.write_u32(0x5000, 0x6000).unwrap();
                    assert_eq!(SystemCalls::starting(&child, &mut m), None, "{case} x64={x64}: starting");

                    let init = import_call(&child, &mut m, "api-ms-win-crt-runtime-l1-1-0.dll", "_initterm_e", &[0, 0]);
                    assert_eq!(init.exit_code, None, "{case} x64={x64}");
                    let set_h = import_call(&child, &mut m, "ucrtbase.dll", "_set_invalid_parameter_handler", &[QUIET]);
                    assert_eq!(set_h.exit_code, None, "{case} x64={x64}");

                    let h3 = import_call(&child, &mut m, "ucrtbase.dll", "_get_osfhandle", &[3]);
                    assert_eq!(h3.exit_code, None, "{case} x64={x64}");
                    let raw3 = if x64 { h3.wide.unwrap() as i64 } else { h3.value as i32 as i64 };
                    m.inner.write_bytes(BUF, b"x").unwrap();
                    let w3 = import_call(&child, &mut m, "ucrtbase.dll", "_write", &[3, u64::from(BUF), 1]);
                    assert_eq!(w3.exit_code, None, "{case} x64={x64}");
                    let wrote3 = w3.value as i32;

                    match runs {
                        "runs:3=-1" => {
                            assert_eq!(raw3, -1, "{case} x64={x64}");
                            assert_eq!(wrote3, -1, "{case} x64={x64}");
                        }
                        "runs:3=type1" => {
                            let ft = import_call(&child, &mut m, "KERNEL32.dll", "GetFileType", &[raw3 as u32 as u64]).value;
                            assert_eq!(ft, 1, "{case} x64={x64}: FILE_TYPE_DISK");
                            assert_eq!(wrote3, 1, "{case} x64={x64}");
                        }
                        other => panic!("{other}"),
                    }
                    if use_std {
                        let h0 = import_call(&child, &mut m, "ucrtbase.dll", "_get_osfhandle", &[0]);
                        let raw0 = if x64 { h0.wide.unwrap() as i64 } else { h0.value as i32 as i64 };
                        assert_eq!(raw0, -2, "{case} x64={x64}: descriptor 0 has no handle");
                    }
                }
            }
        }
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}
