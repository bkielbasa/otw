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
