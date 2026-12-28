//! spawn.rs's own tests: a run's leftovers, the program's processor, and
//! children started, their handles, pipes and scripted input.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A leaf's state (kept by type in `SharedState::ext`) that says when
/// it is dropped, and holds some memory.
struct Leaf {
    bytes: Vec<u8>,
    dropped: Option<std::sync::Arc<AtomicU32>>,
}

impl Default for Leaf {
    fn default() -> Self {
        Leaf { bytes: Vec::new(), dropped: None }
    }
}

impl Drop for Leaf {
    fn drop(&mut self) {
        if let Some(dropped) = &self.dropped {
            dropped.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// A process's state holding 1 MiB in a leaf's state and 64 KiB of
/// its own; the leaf's drops are counted.
fn busy_state() -> (Rc<RefCell<SharedState>>, std::sync::Arc<AtomicU32>) {
    // A state's drop ends its test process; the kernel's tables it
    // touches then are set up first by one ended here, not in the
    // count of what freeing a state frees (#1215).
    drop(SharedState::default());
    let dropped = std::sync::Arc::new(AtomicU32::new(0));
    let shared = Rc::new(RefCell::new(SharedState::default()));
    {
        let mut state = shared.borrow_mut();
        *state.ext.get_mut::<Leaf>() = Leaf { bytes: vec![7; 1 << 20], dropped: Some(dropped.clone()) };
        state.section_bytes.insert(4, vec![1; 64 << 10]);
    }
    (shared, dropped)
}

/// What a process's first thread owns on its stack (the bare-metal
/// kernel's runner: the state, and the loaded program's own handle).
struct Owner {
    _state: Rc<RefCell<SharedState>>,
    _program: Rc<RefCell<SharedState>>,
    _calls: Vec<u64>,
}

#[test]
fn a_given_up_processs_state_goes_with_its_runner() {
    // #370: the runner lives on a stack that is never unwound; the
    // thread that frees the process drops it in its place, and the
    // state goes with the last handle, its leaves' states with it.
    let (shared, dropped) = busy_state();
    assert_eq!(shared.borrow().ext.len(), 1);
    let state = Rc::downgrade(&shared);
    let mut stack = std::mem::ManuallyDrop::new(Owner { _program: shared.clone(), _state: shared, _calls: vec![0; 1024] });
    let ((), freed) = crate::platform::sized::TestHeap::net(|| unsafe { std::mem::ManuallyDrop::drop(&mut stack) });
    assert_eq!(state.strong_count(), 0, "the runner held the last handles");
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert!(freed <= -((1 << 20) + (64 << 10) + 8 * 1024), "freed {freed} bytes");
    // Nothing left to empty, and nothing dropped twice.
    assert_eq!(unsafe { free_left(&state) }, Left::Freed);
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

#[test]
fn a_handle_left_on_a_stopped_threads_stack_still_lets_the_state_go() {
    // A thread given up in the middle of a service keeps a handle and
    // a borrow on its stack, never given back: the state is emptied
    // in its place, past the borrow.
    let (shared, dropped) = busy_state();
    let state = Rc::downgrade(&shared);
    let stopped: &'static Rc<RefCell<SharedState>> = Box::leak(Box::new(shared.clone()));
    std::mem::forget(stopped.borrow_mut());
    let stack = Owner { _program: shared.clone(), _state: shared, _calls: Vec::new() };
    drop(stack);
    assert_eq!(state.strong_count(), 1);
    assert_eq!(dropped.load(Ordering::SeqCst), 0, "still held");
    // The state put in its place is made outside the count (#1215):
    // in unit tests a new state is a new test process, entered in the
    // kernel's tables of processes, one for every test of the run and
    // never shrinking, which then and again grow (all at once) on
    // this thread.
    let empty = SharedState::default();
    let (left, freed) = crate::platform::sized::TestHeap::net(|| unsafe { free_left_into(&state, || empty) });
    assert_eq!(left, Left::Emptied { holders: 1 });
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert!(freed <= -((1 << 20) + (64 << 10)), "freed {freed} bytes");
    // What stays: a new state, empty (its leaves' states not made).
    let kept = state.upgrade().unwrap();
    let kept = unsafe { &*kept.as_ptr() };
    assert_eq!(kept.ext.len(), 0);
    assert!(kept.section_bytes.is_empty());
}

#[test]
fn a_programs_bitness_comes_from_its_headers() {
    let mut image = vec![0u8; 0x200];
    image[..2].copy_from_slice(b"MZ");
    image[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    image[0x80..0x84].copy_from_slice(b"PE\0\0");
    image[0x98..0x9A].copy_from_slice(&0x10Bu16.to_le_bytes());
    assert_eq!(headers_are_64bit(&image), Some(false));
    image[0x98..0x9A].copy_from_slice(&0x20Bu16.to_le_bytes());
    assert_eq!(headers_are_64bit(&image), Some(true));
    assert_eq!(headers_are_64bit(b"MZ OTW: msiexec runs built in\\r\\n"), None);
    assert_eq!(headers_are_64bit(&image[..0x90]), None, "cut short");
    assert_eq!(headers_are_64bit(b"#!/bin/sh"), None);
}

/// The headers of a program for `machine`, PE32+ when `is64`.
fn headers_for(machine: u16, is64: bool) -> Vec<u8> {
    let mut image = vec![0u8; 0x200];
    image[..2].copy_from_slice(b"MZ");
    image[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    image[0x80..0x84].copy_from_slice(b"PE\0\0");
    image[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    image[0x98..0x9A].copy_from_slice(&if is64 { 0x20Bu16 } else { 0x10B }.to_le_bytes());
    image
}

/// OTW on ARM64 runs ARM64 programs, and 32-bit x86 (#1323) and x64
/// (#1338) ones under its interpreter; on x64 all but ARM64 ones (#1315),
/// as each kernel's loader (`ArchProcess::supports_image`).
#[test]
fn a_program_for_another_processor_is_told_apart() {
    let x86 = headers_for(0x14C, false);
    let x64 = headers_for(0x8664, true);
    let arm64 = headers_for(0xAA64, true);
    assert_eq!(pe_machine(&x64), Some(0x8664));
    assert_eq!(pe_machine(b"MZ OTW: msiexec runs built in"), None);
    assert_eq!(other_machine(&x86, Cpu::Arm64), None, "the interpreter runs it");
    assert_eq!(other_machine(&x64, Cpu::Arm64), None, "the interpreter runs it too");
    assert_eq!(other_machine(&arm64, Cpu::Arm64), None);
    assert_eq!(other_machine(&x86, Cpu::X64), None);
    assert_eq!(other_machine(&x64, Cpu::X64), None);
    assert_eq!(other_machine(&arm64, Cpu::X64), Some(0xAA64));
    // An ARM64 machine in a PE32 is no ARM64 program either, nor an
    // x86 machine in a PE32+ an x86 one.
    assert_eq!(other_machine(&headers_for(0xAA64, false), Cpu::Arm64), Some(0xAA64));
    assert_eq!(other_machine(&headers_for(0x14C, true), Cpu::Arm64), Some(0x14C));
    assert_eq!(other_machine(&headers_for(0x8664, false), Cpu::Arm64), Some(0x8664));
    // A 32-bit ARM program runs on neither.
    assert_eq!(other_machine(&headers_for(0x1C4, false), Cpu::Arm64), Some(0x1C4));
    // No PE program: starting it fails its own way.
    assert_eq!(other_machine(b"#!/bin/sh", Cpu::Arm64), None);
    assert_eq!(other_machine(&arm64[..0x84], Cpu::X64), None, "cut short");
    assert_eq!([0x14C, 0x8664, 0xAA64, 0x1C4].map(machine_name), ["x86", "x64", "ARM64", "ARM"]);
    // Hosted, the runner takes any program.
    assert_eq!(THIS_CPU, None);
    assert_eq!(refuse_other_machine(b"C:\\nowhere\\setup.exe"), Ok(()));
}

#[test]
fn the_shell_names_the_program_and_its_processor() {
    let (title, text) = other_machine_notice("tool.arm.exe", 0x1C4, Cpu::Arm64);
    assert_eq!(title, "tool.arm.exe");
    assert!(text.starts_with("tool.arm.exe can't run on this computer. It is made for ARM processors, and this computer has an ARM64 processor."), "{text}");
    assert!(text.ends_with("Look for a version of it made for this computer."), "{text}");
    let (_, text) = other_machine_notice("tool.exe", 0xAA64, Cpu::X64);
    assert!(text.contains("made for ARM64 processors, and this computer has an x64 processor"), "{text}");
    assert!(!text.contains("yet"), "{text}");
    let error = other_machine_error(b"C:\\dl\\setup.exe", 0x14C, Cpu::Arm64);
    assert!(error.starts_with("C:\\dl\\setup.exe is not a valid Win32 application"), "{error}");
    assert!(error.contains("made for x86 processors"), "{error}");
}

#[test]
fn arm64_stub_program_parses_and_imports_kernel32_entry() {
    let bytes = stub_program_arm64_for("OTW_ConHost", 2);
    assert_eq!(headers_are_64bit(&bytes), Some(true));
    let pe = crate::kernel::pe::PeImage::parse(bytes).expect("valid ARM64 PE32+");
    assert!(pe.is_arm64());
    assert_eq!(pe.machine, 0xAA64);
    assert_eq!(pe.subsystem(), 2);
    assert_eq!(pe.entry_rva, 0x1000);
    assert_eq!(pe.imports.len(), 1);
    assert_eq!(pe.imports[0].dll, "KERNEL32.dll");
    assert_eq!(pe.imports[0].first_thunk_rva, 0x1050);
    assert_eq!(pe.imports[0].names.len(), 1);
    assert_eq!(pe.imports[0].names[0].as_str(), Some("OTW_ConHost"));
}

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, GuestMemory, Launcher, LauncherSlot};

pub(super) const STILL_ACTIVE: u32 = 259;
pub(super) const WAIT_TIMEOUT: u32 = 258;
pub(super) const INFINITE: u32 = u32::MAX;
const ERROR_BROKEN_PIPE: u32 = 109;
/// Where the tests' calls keep their strings and structures.
const COMMAND: u32 = 0x1000;
const STARTUP: u32 = 0x1100;
pub(super) const INFO: u32 = 0x1200;
pub(super) const OUT: u32 = 0x1300;
pub(super) const BUFFER: u32 = 0x2000;

/// A program the tests start: Rust code standing in for one, with its
/// own process's context and memory.
pub(super) type Program = fn(&ApiContext, &mut Sparse) -> u32;

thread_local! {
    /// What the last CreateProcess on this thread told the launcher of
    /// the program's bitness (`LaunchOptions::image64`).
    static IMAGE64: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Starts every program as `.0`, alongside its parent on a host thread
/// (as `vm::NestedLauncher` does a VM), through `spawn`.
struct Programs(Program);

impl Launcher for Programs {
    fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: LaunchOptions) -> Result<u32, String> {
        IMAGE64.with(|i| i.set(options.image64));
        let mut child = prepare(parent, path, command_line, directory, options, false);
        let pid = child.pid;
        let program = self.0;
        std::thread::spawn(move || {
            let ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
            while suspended(pid) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let code = program(&ctx, &mut Sparse::new(4));
            ended(&ctx.shared, code);
        });
        Ok(pid)
    }
}

/// A 32-bit KERNEL32 call, as a program makes it.
pub(super) fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// A 32-bit process of its own (a parent), that starts programs as
/// `program`, on a drive with `C:\CHILD.EXE`.
pub(super) fn parent(program: Program) -> (ApiContext, Sparse) {
    let root = crate::win32::crt::TestDir::drive(&format!("spawn-{:?}", std::thread::current().id())).kept();
    std::fs::write(root.join("CHILD.EXE"), b"MZ").unwrap();
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    let launcher: Rc<dyn Launcher> = Rc::new(Programs(program));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.launcher = LauncherSlot(Some(launcher));
    }
    (ctx, Sparse::new(4))
}

/// CreateProcessA("C:\CHILD.EXE", inherit, flags, STARTUPINFO with
/// `std_handles` when given): its process and thread handles.
pub(super) fn create_process(ctx: &ApiContext, memory: &mut Sparse, inherit: bool, flags: u32, std_handles: Option<[u32; 3]>) -> (u32, u32) {
    let _ = memory.write_bytes(COMMAND, b"C:\\CHILD.EXE\0");
    let _ = memory.write_bytes(STARTUP, &[0; 68]);
    let _ = memory.write_u32(STARTUP, 68);
    if let Some(handles) = std_handles {
        let _ = memory.write_u32(STARTUP + 44, 0x100);
        for (index, handle) in handles.iter().enumerate() {
            let _ = memory.write_u32(STARTUP + 56 + 4 * index as u32, *handle);
        }
    }
    let made = call(ctx, memory, "CreateProcessA", &[0, COMMAND, 0, 0, u32::from(inherit), flags, 0, 0, STARTUP, INFO]);
    assert_eq!(made, 1, "CreateProcess succeeds");
    let info = memory.read_bytes(INFO, 8).unwrap();
    (u32::from_le_bytes(info[0..4].try_into().unwrap()), u32::from_le_bytes(info[4..8].try_into().unwrap()))
}

pub(super) fn exit_code(ctx: &ApiContext, memory: &mut Sparse, name: &str, handle: u32) -> u32 {
    assert_eq!(call(ctx, memory, name, &[handle, OUT]), 1);
    memory.read_u32(OUT).unwrap()
}

/// An inheritable anonymous pipe: (read end, write end).
fn pipe(ctx: &ApiContext, memory: &mut Sparse) -> (u32, u32) {
    // SECURITY_ATTRIBUTES: length, descriptor, bInheritHandle.
    let _ = memory.write_bytes(OUT + 8, &[12, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(call(ctx, memory, "CreatePipe", &[OUT, OUT + 4, OUT + 8, 0]), 1);
    (memory.read_u32(OUT).unwrap(), memory.read_u32(OUT + 4).unwrap())
}

/// Read a pipe until it breaks (its writers are gone).
fn read_all(ctx: &ApiContext, memory: &mut Sparse, handle: u32) -> Vec<u8> {
    let mut all = Vec::new();
    while call(ctx, memory, "ReadFile", &[handle, BUFFER, 64, OUT, 0]) == 1 {
        let read = memory.read_u32(OUT).unwrap() as usize;
        all.extend(memory.read_bytes(BUFFER, read).unwrap());
    }
    assert_eq!(ctx.shared.borrow().last_error, ERROR_BROKEN_PIPE);
    all
}

fn write(ctx: &ApiContext, memory: &mut Sparse, handle: u32, text: &[u8]) -> u32 {
    let _ = memory.write_bytes(BUFFER, text);
    call(ctx, memory, "WriteFile", &[handle, BUFFER, text.len() as u32, OUT, 0])
}

#[test]
fn a_child_that_inherits_has_its_parents_open_files_by_number() {
    let dir = crate::win32::crt::TestDir::new("spawn-files").kept();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bundle.exe");
    std::fs::write(&path, b"MZ the bundle").unwrap();
    let parent = ApiContext::default();
    {
        let mut shared = parent.shared.borrow_mut();
        shared.files.insert(0x234, std::fs::File::open(&path).unwrap().into());
        shared.file_paths.insert(0x234, b"C:\\BUNDLE.EXE".to_vec());
        shared.own_inheritable.insert(0x234);
        // One not marked inheritable stays the parent's (#298).
        shared.files.insert(0x238, std::fs::File::open(&path).unwrap().into());
        shared.kernel_handles.reserve_through(0x240);
    }
    for inherit in [true, false] {
        let options = LaunchOptions { inherit, ..Default::default() };
        let mut child = prepare(&parent, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", options, true);
        let state = child.state();
        let state = state.borrow();
        assert_eq!(state.files.contains_key(&0x234), inherit, "inherit: {inherit}");
        assert!(!state.files.contains_key(&0x238), "not inheritable");
        if inherit {
            assert_eq!(state.file_paths[&0x234], b"C:\\BUNDLE.EXE");
            assert!(state.own_inheritable.contains(&0x234), "inheritable in the child too");
            // Its own next files do not take the inherited numbers.
            assert!(state.kernel_handles.frontier() >= 0x240);
        }
    }
    // Listed (PROC_THREAD_ATTRIBUTE_HANDLE_LIST): only those listed.
    let options = LaunchOptions { inherit: true, handles: Some(vec![0x238]), ..Default::default() };
    let mut child = prepare(&parent, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", options, true);
    let state = child.state();
    assert!(state.borrow().files.contains_key(&0x238) && !state.borrow().files.contains_key(&0x234));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_program_created_suspended_starts_when_its_thread_is_resumed() {
    static RAN: AtomicBool = AtomicBool::new(false);
    fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
        RAN.store(true, Ordering::SeqCst);
        0
    }
    let (ctx, mut memory) = parent(child);
    const CREATE_SUSPENDED: u32 = 4;
    let (process, thread) = create_process(&ctx, &mut memory, false, CREATE_SUSPENDED, None);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 50]), WAIT_TIMEOUT);
    assert!(!RAN.load(Ordering::SeqCst), "a suspended program does not run");
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), STILL_ACTIVE);
    // ResumeThread gives the previous suspend count.
    assert_eq!(call(&ctx, &mut memory, "ResumeThread", &[thread]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert!(RAN.load(Ordering::SeqCst));
    assert_eq!(call(&ctx, &mut memory, "ResumeThread", &[thread]), 0);
}

#[test]
fn a_parent_reads_the_output_of_its_running_child_through_a_pipe() {
    // The child writes to its standard output (the pipe's write end,
    // which it inherited); the parent reads the first part while the
    // child still runs, and the rest until the child's end breaks it.
    static FIRST_READ: AtomicBool = AtomicBool::new(false);
    static PIPE_WRITE: AtomicU32 = AtomicU32::new(0);
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let out = call(ctx, memory, "GetStdHandle", &[(-11i32) as u32]);
        // An inherited handle keeps its number.
        assert_eq!(out, PIPE_WRITE.load(Ordering::SeqCst));
        assert_eq!(write(ctx, memory, out, b"hello "), 1);
        while !FIRST_READ.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(write(ctx, memory, out, b"from the child"), 1);
        0
    }
    let (ctx, mut memory) = parent(child);
    let (read, write_end) = pipe(&ctx, &mut memory);
    PIPE_WRITE.store(write_end, Ordering::SeqCst);
    // The parent's end stays its own.
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[read, 1, 0]), 1);
    let (process, _) = create_process(&ctx, &mut memory, true, 0, Some([0, write_end, write_end]));
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[write_end]), 1);
    assert_eq!(call(&ctx, &mut memory, "ReadFile", &[read, BUFFER, 6, OUT, 0]), 1);
    let read_now = memory.read_u32(OUT).unwrap() as usize;
    assert_eq!(memory.read_bytes(BUFFER, read_now).unwrap(), b"hello ");
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), STILL_ACTIVE);
    FIRST_READ.store(true, Ordering::SeqCst);
    assert_eq!(read_all(&ctx, &mut memory, read), b"from the child");
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
}

#[test]
fn the_program_is_read_without_the_parents_lock_and_its_handles_are_as_before() {
    // Firefox's threads waited ~300 ms for its lock while
    // CreateProcessAsUserW found and read the new program's file (#106).
    static STD_OUT: AtomicU32 = AtomicU32::new(0);
    static OWNS_PIPE: AtomicBool = AtomicBool::new(false);
    static PIPE_WRITE: AtomicU32 = AtomicU32::new(0);
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        STD_OUT.store(call(ctx, memory, "GetStdHandle", &[(-11i32) as u32]), Ordering::SeqCst);
        let pid = ctx.shared.borrow().pid;
        OWNS_PIPE.store(kobj::with(|k| k.owns(pid, PIPE_WRITE.load(Ordering::SeqCst))), Ordering::SeqCst);
        0
    }
    let (ctx, mut memory) = parent(child);
    // A 32-bit program's file.
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    std::fs::write(root.join("CHILD.EXE"), stub_program_for("OTW_RunDll32", 2)).unwrap();
    let (read, write_end) = pipe(&ctx, &mut memory);
    PIPE_WRITE.store(write_end, Ordering::SeqCst);
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[read, 1, 0]), 1);
    let (process, thread) = {
        // As the bare-metal kernel runs the call: with the lock.
        let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "CreateProcessA");
        let made = create_process(&ctx, &mut memory, true, 0, Some([0, write_end, write_end]));
        assert_eq!(crate::win32::slow::take_released(), [true], "found and read without the lock, once");
        assert!(crate::kernel::lock::holding());
        made
    };
    // What was read went to the launcher: it reads the file no more.
    assert_eq!(IMAGE64.with(std::cell::Cell::get), Some(false));
    // The handles, as before: the process and its thread, the child's
    // id and its first thread's own id (#1220) in PROCESS_INFORMATION,
    // the inherited pipe by its number as the child's standard output.
    let pid = memory.read_u32(INFO + 8).unwrap();
    let first = memory.read_u32(INFO + 12).unwrap();
    assert!(first != pid && first % 4 == 0, "{first:#x}");
    for handle in [process, thread] {
        match ctx.shared.borrow().sync.objects.get(&handle) {
            Some(crate::win32::sync::Object::Process { pid: of, .. }) => assert_eq!(*of, pid),
            other => panic!("{handle:#x}: {other:?}"),
        }
    }
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(STD_OUT.load(Ordering::SeqCst), write_end);
    assert!(OWNS_PIPE.load(Ordering::SeqCst));
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 0);
    // A program that is not there: ERROR_FILE_NOT_FOUND, looked for
    // without the lock too.
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "CreateProcessA");
    let _ = memory.write_bytes(COMMAND, b"C:\\MISSING.EXE\0");
    assert_eq!(call(&ctx, &mut memory, "CreateProcessA", &[0, COMMAND, 0, 0, 0, 0, 0, 0, STARTUP, INFO]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 2);
    assert_eq!(crate::win32::slow::take_released(), [true]);
}

#[test]
fn a_child_inherits_only_inheritable_handles_and_only_when_asked() {
    static SEEN: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];
    static HANDLES: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
    static RUN: AtomicU32 = AtomicU32::new(0);
    fn child(ctx: &ApiContext, _: &mut Sparse) -> u32 {
        let pid = ctx.shared.borrow().pid;
        let owns = |index: usize| u32::from(kobj::with(|k| k.owns(pid, HANDLES[index].load(Ordering::SeqCst))));
        // Bit 0: the inheritable handle; bit 1: the other one.
        SEEN[RUN.load(Ordering::SeqCst) as usize].store(owns(0) | owns(1) << 1, Ordering::SeqCst);
        0
    }
    let (ctx, mut memory) = parent(child);
    let (kept, inheritable) = pipe(&ctx, &mut memory);
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[kept, 1, 0]), 1);
    HANDLES[0].store(inheritable, Ordering::SeqCst);
    HANDLES[1].store(kept, Ordering::SeqCst);
    for (run, inherit) in [(0, true), (1, false)] {
        RUN.store(run, Ordering::SeqCst);
        let (process, _) = create_process(&ctx, &mut memory, inherit, 0, None);
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    }
    assert_eq!(SEEN[0].load(Ordering::SeqCst), 1, "bInheritHandles: the inheritable handle only");
    assert_eq!(SEEN[1].load(Ordering::SeqCst), 0, "no bInheritHandles: none");
    // Its end closed the handles it had: the pipe's writer is the
    // parent's alone again.
    assert_eq!(write(&ctx, &mut memory, inheritable, b"x"), 1);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[inheritable]), 1);
    assert_eq!(read_all(&ctx, &mut memory, kept), b"x");
}

/// Write SECURITY_ATTRIBUTES (32-bit) with `inherit` at OUT + 8: its
/// address.
fn attributes(memory: &mut Sparse, inherit: bool) -> u32 {
    let _ = memory.write_bytes(OUT + 8, &[12, 0, 0, 0, 0, 0, 0, 0, u8::from(inherit), 0, 0, 0]);
    OUT + 8
}

#[test]
fn a_child_inherits_its_parents_inheritable_events_mutexes_and_semaphores_by_number() {
    // #296: an event, mutex or semaphore made inheritable in its
    // Create call (SECURITY_ATTRIBUTES.bInheritHandle), in an Open
    // call or by DuplicateHandle in its own process stayed the
    // parent's own: the child had nothing at its number. One made
    // inheritable with SetHandleInformation (#291) was shared, but the
    // child, seeing a number below kobj's, took it for none.
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_ABANDONED: u32 = 0x80;
    static HANDLES: [AtomicU32; 7] = [const { AtomicU32::new(0) }; 7];
    static OWNED: AtomicU32 = AtomicU32::new(0);
    static INHERITABLE: AtomicU32 = AtomicU32::new(0);
    static TAKEN: AtomicU32 = AtomicU32::new(u32::MAX);
    static FAILED: AtomicU32 = AtomicU32::new(0);
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let pid = ctx.shared.borrow().pid;
        let handle = |index: usize| HANDLES[index].load(Ordering::SeqCst);
        // Bit n: it has handle n; and has it inheritable in turn.
        // (What fails is noted, not asserted here: a panic on this
        // thread would leave the parent waiting for good.)
        let fails = |bit: u32| FAILED.fetch_or(1 << bit, Ordering::SeqCst);
        for index in 0..HANDLES.len() {
            if kobj::with(|k| k.owns(pid, handle(index))) {
                OWNED.fetch_or(1 << index, Ordering::SeqCst);
                if call(ctx, memory, "GetHandleInformation", &[handle(index), OUT]) != 1 {
                    fails(index as u32);
                }
                if memory.read_u32(OUT) == Some(1) {
                    INHERITABLE.fetch_or(1 << index, Ordering::SeqCst);
                }
            }
        }
        // What it does with them its parent sees.
        for index in [0, 3, 5] {
            if call(ctx, memory, "SetEvent", &[handle(index)]) != 1 {
                fails(8 + index as u32);
            }
        }
        if call(ctx, memory, "ReleaseSemaphore", &[handle(2), 1, 0]) != 1 {
            fails(16);
        }
        // It takes the mutex and ends holding it: abandoned.
        TAKEN.store(call(ctx, memory, "WaitForSingleObject", &[handle(1), 0]), Ordering::SeqCst);
        // The named one is free: taken and given back.
        if call(ctx, memory, "WaitForSingleObject", &[handle(4), 0]) != 0 || call(ctx, memory, "ReleaseMutex", &[handle(4)]) != 1 {
            fails(17);
        }
        0
    }
    let (ctx, mut memory) = parent(child);
    let _ = memory.write_bytes(BUFFER, b"otw-296-named\0");
    let sa = attributes(&mut memory, true);
    let made = [
        // 0..2: inheritable in their Create calls.
        call(&ctx, &mut memory, "CreateEventA", &[sa, 1, 0, 0]),
        call(&ctx, &mut memory, "CreateMutexA", &[sa, 0, 0]),
        call(&ctx, &mut memory, "CreateSemaphoreA", &[sa, 0, 2, 0]),
    ];
    // 3: made inheritable afterwards.
    let later = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[later, 1, 1]), 1);
    // 4: a named mutex, opened inheritable.
    let named = call(&ctx, &mut memory, "CreateMutexA", &[0, 0, BUFFER]);
    let opened = call(&ctx, &mut memory, "OpenMutexA", &[SYNCHRONIZE, 1, BUFFER]);
    // 5: an inheritable duplicate (in its own process) of an event
    // that is not.
    let original = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
    assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, original, u32::MAX, OUT, 0, 1, 2]), 1);
    let duplicate = memory.read_u32(OUT).unwrap();
    assert_ne!(duplicate, original);
    // 6: not inheritable at all (SECURITY_ATTRIBUTES saying FALSE).
    let sa = attributes(&mut memory, false);
    let kept = call(&ctx, &mut memory, "CreateEventA", &[sa, 1, 0, 0]);
    let handles = [made[0], made[1], made[2], later, opened, duplicate, kept];
    assert!(handles.iter().all(|&h| h != 0) && named != 0);
    for (index, &handle) in handles.iter().enumerate() {
        HANDLES[index].store(handle, Ordering::SeqCst);
        if index != 6 {
            assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[handle, OUT]), 1);
            assert_eq!(memory.read_u32(OUT), Some(1), "handle {index} in the parent");
        }
    }
    let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(OWNED.load(Ordering::SeqCst), 0b011_1111, "all but the one not inheritable, by their numbers");
    assert_eq!(INHERITABLE.load(Ordering::SeqCst), 0b011_1111, "inheritable in the child too");
    assert_eq!(FAILED.load(Ordering::SeqCst), 0, "the child's calls on them");
    assert_eq!(TAKEN.load(Ordering::SeqCst), 0, "the child took the mutex");
    for handle in [made[0], later, duplicate, original] {
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]), 0, "{handle:#x}: set by the child");
    }
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[made[2], 0]), 0, "released by the child");
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[made[2], 0]), WAIT_TIMEOUT, "once");
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[made[1], 0]), WAIT_ABANDONED, "the child ended holding it");
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[kept, 0]), WAIT_TIMEOUT);
}

#[test]
fn a_64_bit_child_that_inherits_only_events_mutexes_and_semaphores_is_no_helper() {
    // #296: every inheritable event, mutex or semaphore is a kobj
    // handle now; `is_helper` counts channels (a pipe, a section),
    // not signals, as before.
    fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
        0
    }
    let (ctx, mut memory) = parent(child);
    let pid = ctx.shared.borrow().pid;
    let sa = attributes(&mut memory, true);
    let event = call(&ctx, &mut memory, "CreateEventA", &[sa, 1, 0, 0]);
    let mutex = call(&ctx, &mut memory, "CreateMutexA", &[sa, 0, 0]);
    assert_eq!(kobj::with(|k| k.inheritable(pid).len()), 2);
    ctx.shared.borrow_mut().x64 = true;
    let inherit_all = LaunchOptions { inherit: true, ..LaunchOptions::default() };
    let listed = LaunchOptions { inherit: true, handles: Some(vec![event, mutex]), ..LaunchOptions::default() };
    assert!(!is_helper(&ctx, true, &inherit_all));
    assert!(!is_helper(&ctx, true, &listed));
    // A pipe it inherits makes it one (a browser's content process).
    ctx.shared.borrow_mut().x64 = false;
    let (read, _) = pipe(&ctx, &mut memory);
    ctx.shared.borrow_mut().x64 = true;
    assert!(is_helper(&ctx, true, &inherit_all));
    let listed = LaunchOptions { inherit: true, handles: Some(vec![event, read]), ..LaunchOptions::default() };
    assert!(is_helper(&ctx, true, &listed));
    assert!(!is_helper(&ctx, false, &inherit_all), "a 32-bit child never is");
}

#[test]
fn a_child_inherits_only_the_files_its_parent_marked_inheritable() {
    // #298: a child started with bInheritHandles got every file its
    // parent had open, whatever the file's inheritance, and
    // GetHandleInformation said nothing true of a file. On Windows
    // only those marked (SECURITY_ATTRIBUTES, SetHandleInformation,
    // DuplicateHandle's bInheritHandle) reach it.
    static FILES: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];
    static OWNED: AtomicU32 = AtomicU32::new(0);
    static INHERITABLE: AtomicU32 = AtomicU32::new(0);
    static READ: AtomicU32 = AtomicU32::new(0);
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        for (index, file) in FILES.iter().enumerate() {
            let handle = file.load(Ordering::SeqCst);
            if ctx.shared.borrow().files.contains_key(&handle) {
                OWNED.fetch_or(1 << index, Ordering::SeqCst);
                if call(ctx, memory, "GetHandleInformation", &[handle, OUT]) == 1 && memory.read_u32(OUT) == Some(1) {
                    INHERITABLE.fetch_or(1 << index, Ordering::SeqCst);
                }
            }
        }
        // It reads the file it inherited.
        if call(ctx, memory, "ReadFile", &[FILES[0].load(Ordering::SeqCst), BUFFER, 5, OUT, 0]) == 1 {
            READ.store(memory.read_u32(OUT).unwrap_or(0), Ordering::SeqCst);
        }
        0
    }
    let (ctx, mut memory) = parent(child);
    std::fs::write(crate::win32::crt::drive_root().join("DATA.TXT"), b"hello").unwrap();
    let _ = memory.write_bytes(COMMAND + 0x40, b"C:\\DATA.TXT\0");
    let open = |memory: &mut Sparse, security: u32| {
        // CreateFileA(name, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, security, OPEN_EXISTING, 0, 0)
        let handle = call(&ctx, memory, "CreateFileA", &[COMMAND + 0x40, 0x8000_0000, 3, security, 3, 0, 0]);
        assert_ne!(handle, u32::MAX);
        handle
    };
    let yes = attributes(&mut memory, true);
    let inheritable = open(&mut memory, yes);
    let plain = open(&mut memory, 0);
    let no = attributes(&mut memory, false);
    let said_no = open(&mut memory, no);
    let later = open(&mut memory, 0);
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[later, 1, 1]), 1);
    // An inheritable duplicate of one that is not.
    assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, plain, u32::MAX, OUT, 0, 1, 2]), 1);
    let duplicate = memory.read_u32(OUT).unwrap();
    assert_ne!(duplicate, plain);
    let yes = attributes(&mut memory, true);
    let taken_back = open(&mut memory, yes);
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[taken_back, 1, 0]), 1);
    let files = [inheritable, plain, said_no, later, duplicate, taken_back];
    for (index, (file, inherits)) in files.iter().zip([1, 0, 0, 1, 1, 0]).enumerate() {
        FILES[index].store(*file, Ordering::SeqCst);
        assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[*file, OUT]), 1);
        assert_eq!(memory.read_u32(OUT), Some(inherits), "file {index} in the parent");
    }
    // Without bInheritHandles: none.
    let (process, _) = create_process(&ctx, &mut memory, false, 0, None);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(OWNED.load(Ordering::SeqCst), 0);
    let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(OWNED.load(Ordering::SeqCst), 0b01_1001, "the inheritable ones, by their numbers");
    assert_eq!(INHERITABLE.load(Ordering::SeqCst), 0b01_1001, "and inheritable in the child too");
    assert_eq!(READ.load(Ordering::SeqCst), 5);
    // The duplicate is a handle of its own: closing it leaves the
    // file it was made from open (#300).
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[duplicate]), 1);
    assert_eq!(call(&ctx, &mut memory, "ReadFile", &[plain, BUFFER, 5, OUT, 0]), 1);
    assert_eq!(memory.read_bytes(BUFFER, 5).unwrap(), b"hello");
    // DUPLICATE_CLOSE_SOURCE closes a file's source.
    assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, said_no, u32::MAX, OUT, 0, 0, 3]), 1);
    assert!(!ctx.shared.borrow().files.contains_key(&said_no));
    assert!(ctx.shared.borrow().files.contains_key(&memory.read_u32(OUT).unwrap()));
}

#[test]
fn a_child_inherits_its_parents_inheritable_process_and_thread_handles_by_number() {
    // #299: process and thread handles were never inherited. The
    // parent hands one child a handle to itself (DuplicateHandle of
    // GetCurrentProcess, inheritable), to one of its threads
    // (OpenThread, inheritable) and to its other child (made
    // inheritable with SetHandleInformation); the child waits for its
    // sibling to end through that one.
    const SYNCHRONIZE: u32 = 0x0010_0000;
    static SLEEPER: AtomicU32 = AtomicU32::new(0);
    static GO: AtomicBool = AtomicBool::new(false);
    static HANDLES: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
    static OWNED: AtomicU32 = AtomicU32::new(0);
    static INHERITABLE: AtomicU32 = AtomicU32::new(0);
    static SEEN: [AtomicU32; 6] = [const { AtomicU32::new(0) }; 6];
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let pid = ctx.shared.borrow().pid;
        while SLEEPER.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if pid == SLEEPER.load(Ordering::SeqCst) {
            while !GO.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            return 5;
        }
        let handle = |index: usize| HANDLES[index].load(Ordering::SeqCst);
        for index in 0..HANDLES.len() {
            if ctx.shared.borrow().sync.objects.contains_key(&handle(index)) {
                OWNED.fetch_or(1 << index, Ordering::SeqCst);
                if call(ctx, memory, "GetHandleInformation", &[handle(index), OUT]) == 1 && memory.read_u32(OUT) == Some(1) {
                    INHERITABLE.fetch_or(1 << index, Ordering::SeqCst);
                }
            }
        }
        SEEN[0].store(call(ctx, memory, "GetProcessId", &[handle(0)]), Ordering::SeqCst);
        SEEN[1].store(crate::win32::sync::thread_id_of(ctx, memory, handle(1)).unwrap_or(0), Ordering::SeqCst);
        SEEN[2].store(call(ctx, memory, "WaitForSingleObject", &[handle(0), 0]), Ordering::SeqCst);
        SEEN[3].store(call(ctx, memory, "WaitForSingleObject", &[handle(1), 0]), Ordering::SeqCst);
        // Its sibling's end, through the handle it inherited.
        SEEN[4].store(call(ctx, memory, "WaitForSingleObject", &[handle(2), INFINITE]), Ordering::SeqCst);
        if call(ctx, memory, "GetExitCodeProcess", &[handle(2), OUT]) == 1 {
            SEEN[5].store(memory.read_u32(OUT).unwrap_or(0), Ordering::SeqCst);
        }
        0
    }
    let (ctx, mut memory) = parent(child);
    let me = ctx.shared.borrow().pid;
    let (sleeper, _) = create_process(&ctx, &mut memory, false, 0, None);
    let sleeper_pid = memory.read_u32(INFO + 8).unwrap();
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[sleeper, 1, 1]), 1);
    let duplicate = |memory: &mut Sparse, inherit: u32| {
        assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, u32::MAX, u32::MAX, OUT, 0, inherit, 2]), 1);
        memory.read_u32(OUT).unwrap()
    };
    let myself = duplicate(&mut memory, 1);
    let private = duplicate(&mut memory, 0);
    assert!(myself != u32::MAX && private != myself, "handles of their own, not the pseudo handle");
    let thread_id = crate::win32::tid::new_thread(me);
    let thread = call(&ctx, &mut memory, "OpenThread", &[SYNCHRONIZE, 1, thread_id]);
    let opened = call(&ctx, &mut memory, "OpenProcess", &[SYNCHRONIZE, 0, sleeper_pid]);
    let handles = [myself, thread, sleeper, private, opened];
    for (index, (&handle, inherits)) in handles.iter().zip([1, 1, 1, 0, 0]).enumerate() {
        assert_ne!(handle, 0);
        HANDLES[index].store(handle, Ordering::SeqCst);
        assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[handle, OUT]), 1);
        assert_eq!(memory.read_u32(OUT), Some(inherits), "handle {index} in the parent");
    }
    let (watcher, _) = create_process(&ctx, &mut memory, true, 0, None);
    SLEEPER.store(sleeper_pid, Ordering::SeqCst);
    std::thread::sleep(std::time::Duration::from_millis(20));
    GO.store(true, Ordering::SeqCst);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[watcher, INFINITE]), 0);
    crate::win32::tid::thread_ended(thread_id);
    assert_eq!(OWNED.load(Ordering::SeqCst), 0b111, "the inheritable ones, by their numbers");
    assert_eq!(INHERITABLE.load(Ordering::SeqCst), 0b111, "and inheritable in the child too");
    assert_eq!(SEEN[0].load(Ordering::SeqCst), me, "its parent");
    assert_eq!(SEEN[1].load(Ordering::SeqCst), thread_id, "its parent's thread");
    assert_eq!(SEEN[2].load(Ordering::SeqCst), WAIT_TIMEOUT, "its parent runs");
    assert_eq!(SEEN[3].load(Ordering::SeqCst), WAIT_TIMEOUT, "so does the thread");
    assert_eq!(SEEN[4].load(Ordering::SeqCst), 0, "its sibling ended");
    assert_eq!(SEEN[5].load(Ordering::SeqCst), 5);
}

/// SetWaitableTimer(timer, now): due at once (a relative due time of
/// 100 ns), no period, no routine.
fn set_timer_now(ctx: &ApiContext, memory: &mut Sparse, timer: u32) -> u32 {
    let _ = memory.write_bytes(BUFFER + 0x100, &(-1i64).to_le_bytes());
    call(ctx, memory, "SetWaitableTimer", &[timer, BUFFER + 0x100, 0, 0, 0, 0])
}

#[test]
fn a_child_inherits_its_parents_inheritable_waitable_timers_by_number() {
    // #306: a timer made inheritable (CreateWaitableTimer's
    // SECURITY_ATTRIBUTES, which was not read, SetHandleInformation,
    // an inheritable DuplicateHandle) never reached the child: `kobj`
    // had no timers, and `handed_down` knew processes and threads only.
    static HANDLES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
    static OWNED: AtomicU32 = AtomicU32::new(0);
    static SET: AtomicU32 = AtomicU32::new(0);
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let pid = ctx.shared.borrow().pid;
        for (index, handle) in HANDLES.iter().enumerate() {
            let handle = handle.load(Ordering::SeqCst);
            if kobj::with(|k| k.owns(pid, handle)) {
                OWNED.fetch_or(1 << index, Ordering::SeqCst);
            }
            // The child sets each it has; its parent sees it.
            if set_timer_now(ctx, memory, handle) == 1 {
                SET.fetch_or(1 << index, Ordering::SeqCst);
            }
        }
        0
    }
    let (ctx, mut memory) = parent(child);
    let sa = attributes(&mut memory, true);
    // 0: inheritable in its Create call.
    let made = call(&ctx, &mut memory, "CreateWaitableTimerA", &[sa, 1, 0]);
    // 1: made inheritable afterwards.
    let later = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
    assert_eq!(call(&ctx, &mut memory, "SetHandleInformation", &[later, 1, 1]), 1);
    // 2: an inheritable copy of one that is not.
    let original = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
    assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, original, u32::MAX, OUT, 0, 1, 2]), 1);
    let copy = memory.read_u32(OUT).unwrap();
    // 3: not inheritable.
    let kept = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
    let handles = [made, later, copy, kept];
    assert!(handles.iter().all(|&h| h != 0) && copy != original);
    for (index, &handle) in handles.iter().enumerate() {
        HANDLES[index].store(handle, Ordering::SeqCst);
        assert_eq!(call(&ctx, &mut memory, "GetHandleInformation", &[handle, OUT]), 1);
        assert_eq!(memory.read_u32(OUT), Some(u32::from(index != 3)), "handle {index} in the parent");
    }
    let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(OWNED.load(Ordering::SeqCst), 0b0111, "the inheritable ones, by their numbers");
    assert_eq!(SET.load(Ordering::SeqCst), 0b0111, "the child sets the ones it has");
    for handle in [made, later, copy, original] {
        assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[handle, 0]), 0, "{handle:#x}: set by the child");
    }
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[kept, 0]), WAIT_TIMEOUT);
}

#[test]
fn duplicate_handle_in_its_own_process_gives_a_handle_of_its_own_for_every_kind() {
    // #300: a duplicate of an event, mutex or semaphore (or a process
    // handle) of the process's own was the source's number itself.
    let (ctx, mut memory) = parent(|_, _| 0);
    let duplicate = |memory: &mut Sparse, handle: u32| {
        assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, OUT, 0, 0, 2]), 1);
        let copy = memory.read_u32(OUT).unwrap();
        assert!(copy != handle && copy != 0, "{handle:#x}: a new handle");
        copy
    };
    let event = call(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]);
    let copy = duplicate(&mut memory, event);
    // The same object: what one sets, the other sees.
    assert_eq!(call(&ctx, &mut memory, "SetEvent", &[copy]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0);
    assert_eq!(call(&ctx, &mut memory, "ResetEvent", &[event]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), WAIT_TIMEOUT);
    // Closing the copy leaves the source as it was.
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(call(&ctx, &mut memory, "SetEvent", &[event]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[event, 0]), 0);
    // And the other way round.
    let copy = duplicate(&mut memory, event);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[event]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), 0);
    let semaphore = call(&ctx, &mut memory, "CreateSemaphoreA", &[0, 0, 2, 0]);
    let copy = duplicate(&mut memory, semaphore);
    assert_eq!(call(&ctx, &mut memory, "ReleaseSemaphore", &[copy, 1, 0]), 1);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[semaphore, 0]), 0);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[semaphore, 0]), WAIT_TIMEOUT);
    let mutex = call(&ctx, &mut memory, "CreateMutexA", &[0, 0, 0]);
    let copy = duplicate(&mut memory, mutex);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), 0);
    assert_eq!(call(&ctx, &mut memory, "ReleaseMutex", &[mutex]), 1, "the owner releases it by either handle");
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[mutex, 0]), 0);
    // A waitable timer (#306): the copy was the source's own number.
    let timer = call(&ctx, &mut memory, "CreateWaitableTimerA", &[0, 1, 0]);
    let copy = duplicate(&mut memory, timer);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[timer, 0]), WAIT_TIMEOUT, "not set");
    assert_eq!(set_timer_now(&ctx, &mut memory, copy), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[timer, 0]), 0, "set through the copy");
    // (A timer that fired stays signalled when it is cancelled, as on
    // Windows: `msys1894.c timer`, "fired then cancelled: state 1", #1894.)
    assert_eq!(call(&ctx, &mut memory, "CancelWaitableTimer", &[timer]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]), 0, "cancelled through the source, fired already");
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(set_timer_now(&ctx, &mut memory, timer), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[timer, INFINITE]), 0, "the source fires with its copy closed");
    // A process's handle: the same process.
    let (process, thread) = create_process(&ctx, &mut memory, false, 0, None);
    let copy = duplicate(&mut memory, process);
    assert_eq!(call(&ctx, &mut memory, "GetProcessId", &[copy]), call(&ctx, &mut memory, "GetProcessId", &[process]));
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[copy, INFINITE]), 0);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 0]), 0);
    duplicate(&mut memory, thread);
}

/// An ADVAPI32 call, as a 32-bit program makes it.
fn advapi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
    SystemCalls::call(ctx, memory, "ADVAPI32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

/// A call to `dll`, as a 32-bit program makes it.
fn call_in(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
    SystemCalls::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

#[test]
fn duplicate_handle_of_a_keyed_event_snapshot_or_transaction_names_the_same_object() {
    // #335: these came back as the source's own number.
    const ZERO: u32 = 0x1400;
    const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
    let (ctx, mut memory) = parent(|_, _| 0);
    let duplicate = |memory: &mut Sparse, handle: u32| {
        assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, OUT, 0, 0, 2]), 1, "{handle:#x}");
        let copy = memory.read_u32(OUT).unwrap();
        assert!(copy != handle && copy != 0, "{handle:#x}: a new handle");
        copy
    };
    // A keyed event: released through the copy, taken through the
    // source; the copy closed, the source works on.
    let _ = memory.write_bytes(ZERO, &[0; 8]);
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtCreateKeyedEvent", &[OUT, 0xC000_0000, 0, 0]), 0);
    let event = memory.read_u32(OUT).unwrap();
    let copy = duplicate(&mut memory, event);
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtReleaseKeyedEvent", &[copy, 0x5000, 0, 0]), 0);
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtWaitForKeyedEvent", &[event, 0x5000, 0, ZERO]), 0, "one event");
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtReleaseKeyedEvent", &[copy, 0x5000, 0, 0]), STATUS_INVALID_HANDLE);
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtReleaseKeyedEvent", &[event, 0x5000, 0, 0]), 0);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[event]), 1);
    assert_eq!(call_in(&ctx, &mut memory, "ntdll.dll", "NtWaitForKeyedEvent", &[event, 0x5000, 0, ZERO]), STATUS_INVALID_HANDLE);
    // A toolhelp snapshot: both handles read one list, from one
    // position (as both name one section on Windows).
    let processes = |memory: &mut Sparse, handles: &[u32]| {
        let _ = memory.write_u32(BUFFER, 296);
        let mut listed = u32::from(call(&ctx, memory, "Process32First", &[handles[0], BUFFER]) == 1);
        for turn in 1.. {
            if call(&ctx, memory, "Process32Next", &[handles[turn % handles.len()], BUFFER]) != 1 {
                break;
            }
            listed += 1;
        }
        listed
    };
    let snapshot = call(&ctx, &mut memory, "CreateToolhelp32Snapshot", &[2, 0]);
    assert_ne!(snapshot, u32::MAX);
    let all = processes(&mut memory, &[snapshot]);
    assert!(all >= 1);
    let copy = duplicate(&mut memory, snapshot);
    assert_eq!(processes(&mut memory, &[snapshot, copy]), all, "one position for both handles");
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[snapshot]), 1);
    assert_eq!(processes(&mut memory, &[copy]), all, "the copy works on");
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(call(&ctx, &mut memory, "Process32First", &[copy, BUFFER]), 0);
    // A KTM transaction lives while either handle is open: the source
    // closed, it commits through the copy.
    let transaction = call_in(&ctx, &mut memory, "ktmw32.dll", "CreateTransaction", &[0, 0, 0, 0, 0, 0, 0]);
    assert_ne!(transaction, u32::MAX);
    let copy = duplicate(&mut memory, transaction);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[transaction]), 1);
    assert_eq!(call_in(&ctx, &mut memory, "ktmw32.dll", "CommitTransaction", &[transaction]), 0, "the closed handle");
    assert_eq!(call_in(&ctx, &mut memory, "ktmw32.dll", "CommitTransaction", &[copy]), 1);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    // And the other way round.
    let transaction = call_in(&ctx, &mut memory, "ktmw32.dll", "CreateTransaction", &[0, 0, 0, 0, 0, 0, 0]);
    let copy = duplicate(&mut memory, transaction);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(call_in(&ctx, &mut memory, "ktmw32.dll", "CommitTransaction", &[transaction]), 1);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[transaction]), 1);
}

#[test]
fn duplicate_handle_of_a_registry_key_or_token_is_a_handle_of_its_own_and_a_search_has_none() {
    // #329: these came back as the source's own number, so closing
    // the "copy" closed the original.
    const HKCU: u32 = 0x8000_0001;
    const NAME: u32 = 0x1400;
    const DATA: u32 = 0x1500;
    const SIZE: u32 = 0x1600;
    let (ctx, mut memory) = parent(|_, _| 0);
    let duplicate = |memory: &mut Sparse, handle: u32, options: u32| {
        assert_eq!(call(&ctx, memory, "DuplicateHandle", &[u32::MAX, handle, u32::MAX, OUT, 0, 0, options]), 1, "{handle:#x}");
        let copy = memory.read_u32(OUT).unwrap();
        assert!(copy != handle && copy != 0, "{handle:#x}: a new handle");
        copy
    };
    // A registry key: the copy names the same key.
    let _ = memory.write_bytes(NAME, b"Software\\OTW Duplicate\0");
    assert_eq!(advapi(&ctx, &mut memory, "RegCreateKeyA", &[HKCU, NAME, OUT]), 0);
    let key = memory.read_u32(OUT).unwrap();
    let copy = duplicate(&mut memory, key, 2);
    let _ = memory.write_bytes(NAME, b"Value\0");
    let _ = memory.write_bytes(DATA, b"seven\0");
    assert_eq!(advapi(&ctx, &mut memory, "RegSetValueExA", &[copy, NAME, 0, 1, DATA, 6]), 0);
    let query = |memory: &mut Sparse, key: u32| {
        let _ = memory.write_bytes(DATA, &[0; 8]);
        let _ = memory.write_u32(SIZE, 8);
        let status = advapi(&ctx, memory, "RegQueryValueExA", &[key, NAME, 0, 0, DATA, SIZE]);
        (status, memory.read_bytes(DATA, 5).unwrap())
    };
    assert_eq!(query(&mut memory, key), (0, b"seven".to_vec()), "written through the copy, read through the source");
    // Closing the copy (CloseHandle closes a key, as RegCloseKey does)
    // leaves the source open.
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    assert_eq!(query(&mut memory, key).0, 0);
    assert_ne!(query(&mut memory, copy).0, 0, "the copy is closed");
    // And the other way round, with DUPLICATE_CLOSE_SOURCE.
    let copy = duplicate(&mut memory, key, 3);
    assert_eq!(query(&mut memory, copy), (0, b"seven".to_vec()));
    assert_ne!(query(&mut memory, key).0, 0, "the source is closed");
    assert_eq!(advapi(&ctx, &mut memory, "RegCloseKey", &[copy]), 0);
    // A token (OpenProcessToken): a handle of its own to the same token.
    // (A Windows NT program's: Windows 95 had no tokens.)
    ctx.shared.borrow_mut().needs_nt = true;
    assert_eq!(advapi(&ctx, &mut memory, "OpenProcessToken", &[u32::MAX, 0x8, OUT]), 1);
    let token = memory.read_u32(OUT).unwrap();
    let copy = duplicate(&mut memory, token, 2);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[copy]), 1);
    // TokenUser through the source still works.
    assert_eq!(advapi(&ctx, &mut memory, "GetTokenInformation", &[token, 1, BUFFER, 0x100, SIZE]), 1);
    // A FindFirstFile search is no kernel object: it has no duplicate,
    // and the search goes on.
    let _ = memory.write_bytes(NAME, b"C:\\*\0");
    let search = call(&ctx, &mut memory, "FindFirstFileA", &[NAME, BUFFER]);
    assert_ne!(search, u32::MAX);
    assert_eq!(call(&ctx, &mut memory, "DuplicateHandle", &[u32::MAX, search, u32::MAX, OUT, 0, 0, 2]), 0);
    assert_eq!(call(&ctx, &mut memory, "GetLastError", &[]), 6, "ERROR_INVALID_HANDLE");
    assert_eq!(call(&ctx, &mut memory, "FindClose", &[search]), 1);
}

#[test]
fn terminating_a_running_child_ends_it_with_the_code_given() {
    static PIPE_WRITE: AtomicU32 = AtomicU32::new(0);
    fn child(ctx: &ApiContext, _: &mut Sparse) -> u32 {
        let pid = ctx.shared.borrow().pid;
        assert!(kobj::with(|k| k.owns(pid, PIPE_WRITE.load(Ordering::SeqCst))));
        // Busy until it is ended from outside.
        while !kobj::terminated(pid) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        0
    }
    let (ctx, mut memory) = parent(child);
    let (read, write_end) = pipe(&ctx, &mut memory);
    PIPE_WRITE.store(write_end, Ordering::SeqCst);
    let (process, _) = create_process(&ctx, &mut memory, true, 0, None);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[write_end]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, 20]), WAIT_TIMEOUT);
    assert_eq!(call(&ctx, &mut memory, "TerminateProcess", &[process, 42]), 1);
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 42);
    // Its handles closed with it: the pipe it could write to is broken.
    assert_eq!(read_all(&ctx, &mut memory, read), b"");
}

#[test]
fn a_child_is_given_its_parents_file_as_standard_output() {
    // A 32-bit parent's own file (not a kernel object), inheritable, as
    // the child's standard output: the child gets the same open file
    // by its number (#1209).
    fn child(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let out = call(ctx, memory, "GetStdHandle", &[(-11i32) as u32]);
        assert!(ctx.shared.borrow().files.contains_key(&out));
        u32::from(write(ctx, memory, out, b"logged") != 1)
    }
    let (ctx, mut memory) = parent(child);
    let _ = memory.write_bytes(COMMAND + 0x40, b"C:\\LOG.TXT\0");
    // SECURITY_ATTRIBUTES: length, descriptor, bInheritHandle.
    let _ = memory.write_bytes(OUT + 8, &[12, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    // CreateFileA(name, GENERIC_WRITE, 0, &sa, CREATE_ALWAYS, 0, 0)
    let file = call(&ctx, &mut memory, "CreateFileA", &[COMMAND + 0x40, 0x4000_0000, 0, OUT + 8, 2, 0, 0]);
    assert_ne!(file, u32::MAX);
    let (process, _) = create_process(&ctx, &mut memory, true, 0, Some([0, file, 0]));
    assert_eq!(call(&ctx, &mut memory, "WaitForSingleObject", &[process, INFINITE]), 0);
    assert_eq!(exit_code(&ctx, &mut memory, "GetExitCodeProcess", process), 0);
    assert_eq!(call(&ctx, &mut memory, "CloseHandle", &[file]), 1);
    let root = crate::win32::crt::drive_root();
    assert_eq!(std::fs::read(root.join("LOG.TXT")).unwrap(), b"logged");
}

#[test]
fn the_scripted_input_is_lent_to_a_child_and_given_back_when_it_ends() {
    let (ctx, _) = parent(|_, _| 0);
    let parent_pid = ctx.shared.borrow().pid;
    ctx.shared.borrow_mut().gui.script = Some(["a", "b"].map(String::from).into());
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let state = child.state();
    // It takes it up when it first looks for input.
    assert_eq!(state.borrow().gui.script, Some(Default::default()));
    assert!(reclaim(&state));
    assert_eq!(state.borrow().gui.script, Some(["a", "b"].map(String::from).into()));
    // Meanwhile the parent has none: it neither reads OTW_INPUT again
    // nor counts as idle.
    assert!(ctx.shared.borrow().gui.script_lent);
    assert!(!crate::win32::user::feed_script(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script, Some(Default::default()));
    state.borrow_mut().gui.script.as_mut().unwrap().pop_front();
    ended(&state, 0);
    assert!(reclaim_script(&ctx));
    assert!(!ctx.shared.borrow().gui.script_lent);
    assert_eq!(ctx.shared.borrow().gui.script, Some(["b"].map(String::from).into()));
    // A helper takes none.
    let mut helper = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), true);
    assert!(!ctx.shared.borrow().gui.script_lent);
    let helper_state = helper.state();
    assert_eq!(helper_state.borrow().gui.script, Some(Default::default()));
    assert!(helper_state.borrow().helper);
    ended(&helper_state, 0);
    let _ = parent_pid;
}

#[test]
fn an_empty_script_given_back_leaves_a_program_that_has_not_read_its_own_to_read_otw_input() {
    // #383: vc_redist (OTW_INPUT empty) lent its first program's empty
    // script to the copies of itself it started; they gave it back to
    // process 1 after the first program had ended. The next run's first
    // program, process 1 again, took that up as its script before
    // reading OTW_INPUT, and NotepadNext's installer waited on its
    // first page for clicks that never came.
    let mut shared = SharedState::default();
    assert_eq!(shared.gui.script, None);
    take_back(&mut shared, Script::default());
    assert_eq!(shared.gui.script, None, "it still reads OTW_INPUT on first use");
    // One that had its script (lent, waiting) keeps what it has.
    shared.gui.script = Some(["t 3"].map(String::from).into());
    take_back(&mut shared, Script::default());
    assert_eq!(shared.gui.script, Some(["t 3"].map(String::from).into()));
    // What is left of a script comes back before what it has.
    take_back(&mut shared, Script { commands: ["d", "u"].map(String::from).into(), wait: 0, until: None });
    assert_eq!(shared.gui.script, Some(["d", "u", "t 3"].map(String::from).into()));
}

#[test]
fn a_new_run_drops_what_the_last_runs_programs_gave_back_to_process_1() {
    // #383: kept in the kernel objects, which outlive a run in one
    // process (a test that runs vc_redist, then an installer, then the
    // program), it was taken up by the next run's first program.
    // (Another program's id drawn as a process's is: one written out may
    // be the first program's, which the counter gives too, #2133.)
    let other = crate::win32::tid::next_id();
    let first = crate::win32::tid::first_program();
    let mut k = kobj::Kernel::default();
    k.scripts.insert(first, Script::default());
    k.scripts.insert(other, Script { commands: ["d"].map(String::from).into(), wait: 0, until: None });
    new_run_in(&mut k);
    assert!(!k.scripts.contains_key(&first));
    assert!(k.scripts.contains_key(&other), "a running program's is its own");
}

/// #2104: notepadpp_unicode's first run ended Notepad++ with Alt+F4
/// before the script's Alt-up was fed; the next run's Notepad++ took Alt
/// (and F4) held from the keyboard as its window took the foreground,
/// and its Ctrl+O was Ctrl+Alt+O. A new run's keyboard has nothing held.
#[test]
fn a_new_run_starts_with_nothing_held_on_the_scripts_keyboard() {
    use crate::win32::keystate::held;
    held::forget();
    held::fed_by_script();
    for (vk, down) in [(0x12, true), (0x73, true)] {
        held::delivered(&crate::win32::RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
    assert_eq!(held::now().map(|h| h.keys[0x12] & 0x80), Some(0x80));
    new_run_in(&mut kobj::Kernel::default());
    assert_eq!(held::now(), None);
    held::forget();
}

#[test]
fn a_new_runs_first_program_is_not_the_parent_of_what_the_last_one_left_running() {
    // #761: notepadpp_unicode's installer (process 1) started Notepad++
    // (0x1014) from its Finish page and ended; Notepad++ ran on. The
    // next run's Notepad++, process 1 again, found 0x1014's window in
    // front, took it for its child's and handed it its whole script:
    // its own window never had its Alt+F4.
    //
    // The ids are drawn as a process's are (#2133): the first program's
    // id comes from the same counter, and once it was 0x1030, the id this
    // test wrote out for the new run's child, which then was the first
    // program itself (script_destination None).
    let [npp, helper, child] = [(); 3].map(|()| crate::win32::tid::next_id());
    let first = crate::win32::tid::first_program();
    let mut k = kobj::Kernel::default();
    k.processes.insert(first, kobj::Process { exit: Some(0), ..Default::default() });
    k.processes.insert(npp, kobj::Process { parent: first, ..Default::default() });
    k.processes.insert(helper, kobj::Process { parent: npp, ..Default::default() });
    k.set_foreground(npp, 0x201000);
    assert_eq!(script_destination(&k, first, "k 13"), Some(npp), "the family it was");
    new_run_in(&mut k);
    // The new process 1.
    k.processes.insert(first, kobj::Process::default());
    assert!(!crate::win32::foreground::descends(&k, npp, first));
    assert!(!crate::win32::foreground::descends(&k, helper, first));
    assert!(crate::win32::foreground::descends(&k, helper, npp), "their own family stays");
    assert_eq!(script_destination(&k, first, "k 13"), None);
    // The desktop has the foreground: the new program's window takes it.
    assert_eq!((k.foreground.pid, k.foreground.hwnd), (0, 0));
    assert!(k.take_foreground(first, 0x1000));
    // What it starts in this run is its family.
    k.processes.insert(child, kobj::Process { parent: first, ..Default::default() });
    k.set_foreground(child, 0x202000);
    assert_eq!(script_destination(&k, first, "k 13"), Some(child));
}

#[test]
fn a_run_stops_what_its_first_program_left_running_and_names_it() {
    // #762: the installer (process 1) started Notepad++ (0x1014) from
    // its Finish page and ended; Notepad++ had started a helper
    // (0x1020, created suspended, never resumed). The run ends with
    // the installer, and both are stopped, as a job object ends its
    // processes; a program of no one's (a service, 0x1030) and one
    // that ended (0x1040) are left as they are.
    //
    // The ids are drawn as a process's are, not written out: ending a
    // process, even one of a kernel of the test's own, gives up its
    // file locks and share modes in the tables every test shares, and
    // 0x1014 and 0x1020 were the ids of the fifth and eighth process
    // or thread the test run made. A test of the locks that ran as
    // one of them lost its lock halfway (#1210).
    assert_eq!(Leftovers::default(), Leftovers::Stop, "unless the caller asks to wait or leave them");
    let [npp, helper, service, done] = [(); 4].map(|()| crate::win32::tid::next_id());
    let first = crate::win32::tid::first_program();
    let mut k = kobj::Kernel::default();
    k.processes.insert(first, kobj::Process { exit: Some(0), image: "npp.Installer.exe".into(), ..Default::default() });
    k.processes.insert(npp, kobj::Process { parent: first, image: "notepad++.exe".into(), ..Default::default() });
    k.processes.insert(helper, kobj::Process { parent: npp, suspended: true, image: "helper.exe".into(), ..Default::default() });
    k.processes.insert(service, kobj::Process { parent: 0, image: "msiexec.exe".into(), ..Default::default() });
    k.processes.insert(done, kobj::Process { parent: first, exit: Some(0), image: "done.exe".into(), ..Default::default() });
    let left = vec![(npp, "notepad++.exe".to_string()), (helper, "helper.exe".to_string())];
    assert_eq!(leftovers_in(&k), left);
    assert_eq!(stop_leftovers_in(&mut k), left, "what was stopped, named");
    assert_eq!(unreleased_in(&k, &[npp, helper]), [npp, helper], "the run waits until their runner lets them go");
    for pid in [npp, helper] {
        let process = &k.processes[&pid];
        assert_eq!(process.exit, Some(STOPPED_EXIT_CODE), "{pid:#x} ended");
        // Its threads see it and stop: waits return, a suspended
        // one is not resumed but leaves its wait to be resumed.
        assert!(process.terminated, "{pid:#x} was ended by another");
    }
    assert_eq!(k.processes[&service].exit, None, "not the run's");
    assert_eq!(k.processes[&done].exit, Some(0), "its own exit code stays");
    assert!(leftovers_in(&k).is_empty());
    assert!(stop_leftovers_in(&mut k).is_empty(), "nothing is stopped twice");
    // The next run then starts with nothing of this one's running.
    new_run_in(&mut k);
    k.processes.insert(first, kobj::Process::default());
    assert!(leftovers_in(&k).is_empty());
}

#[test]
fn a_program_started_is_known_by_its_file_name() {
    // What a run says it stopped (#762).
    let (ctx, _) = parent(|_, _| 0);
    let mut child = prepare(&ctx, b"C:\\Program Files\\Notepad++\\notepad++.exe", b"", b"", LaunchOptions::default(), false);
    assert_eq!(kobj::with(|k| k.processes[&child.pid].image.clone()), "notepad++.exe");
    ended(&child.state(), 0);
}

#[test]
fn a_stopped_program_is_waited_for_until_its_runner_lets_it_go() {
    // #762: a run stops what its first program left, then waits until
    // each is let go (`ended`: its script given back), not until its
    // host thread ends (it once parked for good on the Linux runner,
    // #770: the stopped Notepad++ of notepadpp's installer did, and
    // the run waited its whole 30 s for nothing).
    let (ctx, _) = parent(|_, _| 0);
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let pid = child.pid;
    kobj::with(|k| {
        k.processes.get_mut(&pid).unwrap().terminated = true;
        assert!(k.end(pid, STOPPED_EXIT_CODE));
    });
    assert_eq!(kobj::exit_code(pid), Some(STOPPED_EXIT_CODE), "it has ended");
    assert_eq!(unreleased(&[pid]), [pid], "but is not let go yet");
    ended(&child.state(), STOPPED_EXIT_CODE);
    assert!(unreleased(&[pid]).is_empty());
    assert_eq!(kobj::exit_code(pid), Some(STOPPED_EXIT_CODE), "the code it was stopped with stays");
    // One the kernel objects never knew is nothing to wait for.
    assert!(unreleased(&[0xFFFF_FFF0]).is_empty());
}

#[test]
fn the_headless_runner_waits_for_the_program_holding_the_script_its_first_one_lent() {
    // #87: the first program (process 1 of the headless runner) starts
    // another, lends it the script and exits: the run ends only after
    // the one it started does.
    static GO: AtomicBool = AtomicBool::new(false);
    fn child(_: &ApiContext, _: &mut Sparse) -> u32 {
        while !GO.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        0
    }
    let (ctx, mut memory) = parent(child);
    let first = crate::win32::tid::first_program();
    ctx.shared.borrow_mut().pid = first;
    ctx.shared.borrow_mut().gui.script = Some(["t 60", "s shot.ppm", "q"].map(String::from).into());
    let (process, _) = create_process(&ctx, &mut memory, false, 0, None);
    let pid = call(&ctx, &mut memory, "GetProcessId", &[process]);
    assert!(kobj::with(|k| k.script_holders.contains(&pid)), "it holds the script");
    let waiter = std::thread::spawn(|| {
        wait_for_script_holders(std::time::Duration::from_millis(5));
        std::time::Instant::now()
    });
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert!(!waiter.is_finished(), "the run waits while the program it started runs");
    let released = std::time::Instant::now();
    GO.store(true, Ordering::SeqCst);
    let done = waiter.join().unwrap();
    assert!(done >= released, "it ended only after the second program did");
    assert!(!kobj::with(|k| k.script_held()));
    // The script it never took up came back to process 1. Taken back
    // here: left in the kernel objects, which every test shares, the
    // next test running as process 1 (`ApiContext::default()`) took
    // it up as its own and waited 60 s at its "t 60" (#272).
    // (Another test running as process 1 meanwhile may have taken it
    // first: either way none is left.)
    let _ = reclaim_script(&ctx);
    assert!(kobj::with(|k| !k.scripts.contains_key(&first)));
}

#[test]
fn a_program_started_without_scripted_input_left_is_not_waited_for() {
    // Nothing to play: the headless runner ends with its first program,
    // as before (a program left running is not waited for).
    let (ctx, _) = parent(|_, _| 0);
    ctx.shared.borrow_mut().pid = crate::win32::tid::first_program();
    ctx.shared.borrow_mut().gui.script = Some(Default::default());
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    assert!(!kobj::with(|k| k.script_holders.contains(&child.pid)));
    // A helper takes no input, so it holds none either.
    ctx.shared.borrow_mut().gui.script = Some(["t 5"].map(String::from).into());
    let mut helper = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), true);
    assert!(!kobj::with(|k| k.script_holders.contains(&helper.pid)));
    ended(&child.state(), 0);
    ended(&helper.state(), 0);
}

#[test]
fn scripted_input_goes_to_the_family_member_whose_window_is_the_foreground_one() {
    // #134: WiX Burn's user interface (0x100) starts its elevated
    // engine (0x200), which is lent the script but shows no window: the
    // next key goes back to the user interface, whose window is the
    // foreground one.
    use crate::win32::kobj::{Kernel, Process};
    let mut k = Kernel::default();
    for (pid, parent) in [(0x100, 1), (0x200, 0x100), (0x300, 0)] {
        k.processes.insert(pid, Process { parent, ..Process::default() });
    }
    k.set_foreground(0x100, 0x1010);
    assert_eq!(script_destination(&k, 0x200, "kd 0x12"), Some(0x100));
    assert_eq!(script_destination(&k, 0x200, "m 10 20"), Some(0x100));
    // Waits, screenshots and the like stay where they are.
    assert_eq!(script_destination(&k, 0x200, "t 150"), None);
    assert_eq!(script_destination(&k, 0x200, "s shot.ppm"), None);
    // The one with the foreground keeps it.
    assert_eq!(script_destination(&k, 0x100, "k 65 a"), None);
    // A setup program's child that shows its wizard (it may take the
    // foreground: its parent had it) gets the parent's keys.
    assert!(k.take_foreground(0x200, 0x2010));
    assert_eq!(script_destination(&k, 0x100, "k 13"), Some(0x200));
    // Not to a process of another family, nor while no window has the
    // foreground, nor to one that ended.
    k.set_foreground(0x300, 0x3010);
    assert_eq!(script_destination(&k, 0x100, "k 13"), None);
    k.set_foreground(0x200, 0);
    assert_eq!(script_destination(&k, 0x100, "k 13"), None);
    k.set_foreground(0x200, 0x2010);
    k.processes.get_mut(&0x200).unwrap().exit = Some(0);
    assert_eq!(script_destination(&k, 0x100, "k 13"), None);
}

#[test]
fn a_script_handed_over_goes_on_where_it_stopped_and_comes_back() {
    let (ctx, _) = parent(|_, _| 0);
    let wait = std::time::Instant::now() + std::time::Duration::from_secs(60);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.script = Some(["t 150", "k 13"].map(String::from).into());
        shared.gui.script_until = Some(wait);
    }
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let child_pid = child.pid;
    let state = child.state();
    let child_ctx = ApiContext { shared: state.clone(), ..ApiContext::default() };
    assert!(reclaim(&state));
    // The child hands it back to its parent (with "kd 0x12" first).
    let parent_pid = ctx.shared.borrow().pid;
    hand_over(&child_ctx, parent_pid, String::from("kd 0x12"));
    assert!(state.borrow().gui.script_lent);
    assert!(reclaim_script(&ctx));
    let shared = ctx.shared.borrow();
    assert_eq!(shared.gui.script, Some(["kd 0x12", "t 150", "k 13"].map(String::from).into()));
    assert_eq!(shared.gui.script_until, Some(wait));
    assert!(!shared.gui.script_lent);
    drop(shared);
    // The child ends with nothing: the parent's script stays as it is.
    ended(&state, 0);
    assert!(reclaim_script(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(3));
    assert_eq!(ctx.shared.borrow().gui.script_until, Some(wait));
    let _ = child_pid;
}

#[test]
fn a_program_whose_window_is_the_foreground_one_takes_back_what_a_child_never_took_up() {
    // #134: WiX Burn's user interface starts its elevated engine, which
    // is lent the script but never looks for input (its message window
    // is 0 x 0 and its first thread waits on a pipe). The user
    // interface's window is the foreground one: it takes the script
    // back and goes on.
    let (ctx, _) = parent(|_, _| 0);
    let me = ctx.shared.borrow().pid;
    ctx.shared.borrow_mut().gui.script = Some(["k 67 c"].map(String::from).into());
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let child_state = child.state();
    // Not while another window has the foreground.
    kobj::with(|k| k.set_foreground(0, 0));
    assert!(!take_back_unclaimed(&ctx));
    kobj::with(|k| k.set_foreground(me, 0x1010));
    assert!(take_back_unclaimed(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script, Some(["k 67 c"].map(String::from).into()));
    assert!(!ctx.shared.borrow().gui.script_lent);
    // The child finds nothing when it looks, and gives nothing back.
    assert!(!reclaim(&child_state));
    ended(&child_state, 0);
    assert!(reclaim_script(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(1));
}

#[test]
fn a_child_lent_an_empty_script_answers_its_message_box_at_once() {
    // #142: the headless runner had no input to give (no OTW_INPUT).
    // Firefox's stub installer, started by its self-extractor, was
    // still lent that empty script when it put up "Firefox couldn't
    // be installed": its message loop only peeks and waits alertably,
    // so it never took the script up, and the box waited for input
    // forever. A box looks for input: it takes the script up, finds
    // nothing, and is answered with its first button.
    let (ctx, mut memory) = parent(|_, _| 0);
    ctx.shared.borrow_mut().gui.script = Some(VecDeque::new());
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let child_ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
    assert!(child_ctx.shared.borrow().gui.script_lent);
    assert!(!crate::win32::user::interactive(&child_ctx, &memory));
    assert!(!child_ctx.shared.borrow().gui.script_lent);
    // MB_OKCANCEL | MB_ICONSTOP: OK.
    assert_eq!(crate::win32::controls::message_box(&child_ctx, &mut memory, 0, b"It looks like Firefox couldn't be installed.", b"Firefox Installer", 0x11), 1);
}

#[test]
fn a_child_lent_a_script_with_input_shows_its_box_to_it() {
    let (ctx, memory) = parent(|_, _| 0);
    ctx.shared.borrow_mut().gui.script = Some(["k 13"].map(String::from).into());
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let child_ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
    assert!(crate::win32::user::interactive(&child_ctx, &memory));
    assert_eq!(child_ctx.shared.borrow().gui.script, Some(["k 13"].map(String::from).into()));
}

#[test]
fn a_script_given_back_to_a_program_that_then_ends_goes_on_to_its_parent() {
    // The parent waits for a child that waits for its own: the
    // grandchild gives the input back to the child, which ends at once
    // (without looking for input); the input goes on to the parent.
    let (ctx, _) = parent(|_, _| 0);
    ctx.shared.borrow_mut().gui.script = Some(["a"].map(String::from).into());
    let mut child = prepare(&ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let child_ctx = ApiContext { shared: child.state(), ..ApiContext::default() };
    let mut grandchild = prepare(&child_ctx, b"C:\\CHILD.EXE", b"", b"", LaunchOptions::default(), false);
    let grandchild_state = grandchild.state();
    ended(&grandchild_state, 0);
    ended(&child_ctx.shared, 0);
    assert!(reclaim_script(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script, Some(["a"].map(String::from).into()));
}

#[test]
fn a_script_given_back_by_an_orphan_goes_to_the_nearest_running_ancestor() {
    let (first, second, third) = kobj::with(|k| {
        let first = k.new_pid(0, false);
        let second = k.new_pid(first, false);
        let third = k.new_pid(second, false);
        (first, second, third)
    });
    kobj::with(|k| {
        k.end(second, 0);
        k.give_back_script(third, Script { commands: ["x".to_string()].into(), wait: 0, until: None });
    });
    let script = kobj::with(|k| k.scripts.remove(&first)).expect("the first has it");
    assert_eq!(script.commands, VecDeque::from(["x".to_string()]));
    assert!(kobj::with(|k| k.scripts.remove(&second)).is_none());
}

#[test]
fn a_child_of_a_job_reports_its_end_to_the_jobs_port() {
    let (ctx, mut memory) = parent(|_, _| 3);
    let me = ctx.shared.borrow().pid;
    let (job, port) = kobj::with(|k| (k.new_job(me).unwrap(), 0x77));
    kobj::with(|k| k.job(me, job).unwrap().port = Some((me, port, 0x55)));
    let (process, _) = create_process(&ctx, &mut memory, false, 4, None);
    let pid = crate::win32::sync::process_id(&ctx, process).unwrap();
    kobj::with(|k| k.assign(me, job, pid));
    assert_eq!(call(&ctx, &mut memory, "ResumeThread", &[process]), 1);
    // (Not waited for through the API: the wait takes the packets in
    // for the port.)
    while kobj::exit_code(pid).is_none() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let packets = kobj::take_packets(me);
    assert!(packets.contains(&(port, kobj::JOB_MSG_NEW_PROCESS, 0x55, pid as u64)));
    assert!(packets.contains(&(port, kobj::JOB_MSG_EXIT_PROCESS, 0x55, pid as u64)));
    assert!(packets.contains(&(port, kobj::JOB_MSG_ACTIVE_PROCESS_ZERO, 0x55, 0)));
}

/// #511: the built-in programs in SysWOW64 are WOW64 ones (subsystem
/// version 6.0: told 64-bit Windows 10, with the file system
/// redirector); the same programs elsewhere stay as they were.
#[test]
fn syswow64s_built_in_programs_are_wow64_ones() {
    assert!(in_syswow64(b"C:\\WINDOWS\\SysWOW64\\cmd.exe"));
    assert!(in_syswow64(b"c:\\windows\\syswow64\\CMD.EXE"));
    assert!(!in_syswow64(b"C:\\WINDOWS\\SysWOW64\\sub\\cmd.exe"));
    assert!(!in_syswow64(b"C:\\WINDOWS\\SysWOW64x\\cmd.exe"));
    assert!(!in_syswow64(b"C:\\WINDOWS\\SYSTEM\\cmd.exe"));
    for file in crate::win32::crt::WOW64_BUILTINS {
        // (Started by a program for Windows NT: SysWOW64's stays 32-bit.)
        let wow64 = builtin_program_for(format!("C:\\WINDOWS\\SysWOW64\\{file}").as_bytes(), file.as_bytes(), b"C:\\", true).unwrap();
        let native = builtin_program_for(format!("C:\\WINDOWS\\SYSTEM\\{file}").as_bytes(), file.as_bytes(), b"C:\\", false).unwrap();
        assert_eq!(native, builtin_program(file).unwrap(), "{file}");
        let (wow64, native) = (crate::kernel::pe::PeImage::parse(wow64).unwrap(), crate::kernel::pe::PeImage::parse(native).unwrap());
        assert!(!wow64.is64 && !native.is64, "{file}");
        assert!(crate::win32::unicode::needs_nt(&wow64), "{file}");
        assert!(!crate::win32::unicode::needs_nt(&native), "{file}");
        // The same program: subsystem and entry.
        assert_eq!(wow64.subsystem(), native.subsystem(), "{file}");
    }
    // An image that is not an i386 one stays as it is.
    let x64 = stub_program_x64_for("OTW_RegSvr32", 2);
    assert_eq!(as_wow64_program(x64.clone()), x64);
}

/// regsvr32 is as wide as the DLL it is given: a 64-bit DLL, by a
/// relative or full path, gets the x86-64 stub; a 32-bit one (or none
/// found) the 32-bit stub; other built-in programs stay 32-bit.
#[test]
fn regsvr32_is_as_wide_as_its_dll() {
    let root = crate::win32::crt::TestDir::drive("regsvr32-width").kept();
    std::fs::create_dir_all(root.join("App")).unwrap();
    std::fs::write(root.join("App/WIDE.DLL"), stub_program_x64_for("OTW_Nothing", 2)).unwrap();
    std::fs::write(root.join("App/NARROW.DLL"), stub_program("OTW_Nothing")).unwrap();
    let x64 = stub_program_x64_for("OTW_RegSvr32", 2);
    assert_eq!(headers_are_64bit(&x64), Some(true));
    assert_eq!(&x64[0x44..0x46], &0x8664u16.to_le_bytes());
    for by_nt in [false, true] {
        let wide = builtin_program_for(b"REGSVR32.EXE", br#"regsvr32.exe /s "C:\App\WIDE.DLL""#, b"C:\\", by_nt).unwrap();
        assert_eq!(wide, x64);
        assert!(builtin_is64(b"regsvr32.exe", b"regsvr32 /s WIDE.DLL", b"C:\\App", by_nt));
        assert!(!builtin_is64(b"REGSVR32.EXE", b"regsvr32 /s NARROW.DLL", b"C:\\App", by_nt));
        assert!(!builtin_is64(b"REGSVR32.EXE", b"regsvr32 /s MISSING.DLL", b"C:\\App", by_nt));
        assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 NARROW.DLL", b"C:\\App", by_nt), builtin_program("REGSVR32.EXE"));
    }
    // SysWOW64's (#511): the 32-bit kind a 32-bit program under WOW64
    // starts, for a 32-bit DLL; still the 64-bit one for a 64-bit DLL.
    let wow64 = b"C:\\WINDOWS\\SysWOW64\\regsvr32.exe";
    assert_eq!(builtin_program_for(wow64, b"regsvr32 WIDE.DLL", b"C:\\App", true).unwrap(), x64);
    let narrow = builtin_program_for(wow64, b"regsvr32 NARROW.DLL", b"C:\\App", true).unwrap();
    assert_eq!(narrow, as_wow64_program(builtin_program("REGSVR32.EXE").unwrap()));
    assert!(!builtin_is64(b"SC.EXE", b"sc query WIDE.DLL", b"C:\\App", true));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// #535: cmd, rundll32 and msiexec in SYSTEM (64-bit Windows'
/// System32) are x86-64 programs for a caller for Windows NT, with
/// their own functions and subsystems (cmd a console program); for a
/// Windows 95 caller the 32-bit kind; in SysWOW64 always the WOW64
/// one. Others (sc, conhost) stay 32-bit.
#[test]
fn system32s_cmd_rundll32_and_msiexec_are_64_bit_for_a_caller_for_nt() {
    for (file, function, subsystem) in [("cmd.exe", "OTW_Cmd", 3), ("RUNDLL32.EXE", "OTW_RunDll32", 2), ("msiexec.exe", "OTW_MsiExec", 2), ("OpenWith.exe", "OTW_OpenWith", 2)] {
        let system = format!("C:\\WINDOWS\\SYSTEM\\{file}");
        let x64 = builtin_program_for(system.as_bytes(), file.as_bytes(), b"C:\\", true).unwrap();
        assert_eq!(x64, stub_program_x64_for(function, subsystem), "{file}");
        let image = crate::kernel::pe::PeImage::parse(x64).unwrap();
        assert!(image.is64, "{file}");
        assert_eq!(image.subsystem(), subsystem, "{file}");
        assert_eq!(image.imports[0].names[0].as_str(), Some(function), "{file}");
        assert!(builtin_is64(system.as_bytes(), b"", b"C:\\", true));
        assert_eq!(probe(system.as_bytes(), false, file.as_bytes(), b"C:\\", true).is64, Ok(true));
        // A Windows 95 caller.
        assert_eq!(builtin_program_for(system.as_bytes(), file.as_bytes(), b"C:\\", false), builtin_program(file));
        assert!(!builtin_is64(system.as_bytes(), b"", b"C:\\", false));
        // SysWOW64's.
        let wow64 = format!("C:\\WINDOWS\\SysWOW64\\{file}");
        assert!(!builtin_is64(wow64.as_bytes(), b"", b"C:\\", true));
        assert_eq!(builtin_program_for(wow64.as_bytes(), file.as_bytes(), b"C:\\", true), builtin_program(file).map(as_wow64_program));
    }
    for file in ["SC.EXE", "CONHOST.EXE", "SERVICES.EXE"] {
        assert!(!builtin_is64(format!("C:\\WINDOWS\\SYSTEM\\{file}").as_bytes(), b"", b"C:\\", true), "{file}");
    }
}

/// #660: Windows Installer's custom action server (`msiexec
/// -Embedding`) is as wide as its folder says, whoever starts it:
/// System32's (OTW's SYSTEM) a 64-bit process also for a Windows 95
/// msiexec, SysWOW64's a WOW64 one also for a 64-bit msiexec.
#[test]
fn the_custom_action_servers_width_is_its_folders() {
    let line = |folder: &str| format!("\"C:\\WINDOWS\\{folder}\\msiexec.exe\" -Embedding 3 \"C:\\WINDOWS\\TEMP\\MSI1.tmp\" Entry");
    assert!(is_custom_action_server(line("SYSTEM").as_bytes()));
    assert!(is_custom_action_server(b"msiexec.exe -embedding 3 a b"));
    assert!(!is_custom_action_server(b"msiexec.exe /i -Embedding.msi"));
    assert!(!is_custom_action_server(b"-Embedding"));
    for by_nt in [false, true] {
        let system = line("SYSTEM");
        assert!(builtin_is64(b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", system.as_bytes(), b"C:\\", by_nt), "by NT {by_nt}");
        let program = builtin_program_for(b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", system.as_bytes(), b"C:\\", by_nt).unwrap();
        assert_eq!(program, stub_program_x64_for("OTW_MsiExec", 2));
        let wow64 = line("SysWOW64");
        assert!(!builtin_is64(b"C:\\WINDOWS\\SysWOW64\\msiexec.exe", wow64.as_bytes(), b"C:\\", by_nt));
        let program = builtin_program_for(b"C:\\WINDOWS\\SysWOW64\\msiexec.exe", wow64.as_bytes(), b"C:\\", by_nt).unwrap();
        assert_eq!(program, as_wow64_program(builtin_program("MSIEXEC.EXE").unwrap()));
    }
    // Another built-in program is not one.
    assert!(!builtin_is64(b"C:\\WINDOWS\\SYSTEM\\cmd.exe", b"cmd -Embedding 3 a b", b"C:\\", false));
}

/// #689: the 32-bit rundll32 and regsvr32 a Windows 95 program (or the
/// shell) starts are NT's, under WOW64, when the DLL they are given is
/// a 32-bit one built for Windows NT: told Windows 10, the 32-bit
/// registry view, NT's environment. A Windows 95 DLL's (or one not
/// found, or a 64-bit one's) stay as they were.
#[test]
fn rundll32_and_regsvr32_given_a_dll_for_windows_nt_run_as_windows_nt_s() {
    let root = crate::win32::crt::TestDir::drive("builtin-nt-dll").kept();
    std::fs::create_dir_all(root.join("App")).unwrap();
    let nt = as_wow64_program(stub_program("OTW_Nothing"));
    assert!(crate::win32::unicode::needs_nt(&crate::kernel::pe::PeImage::parse(nt.clone()).unwrap()));
    std::fs::write(root.join("App/NT.DLL"), &nt).unwrap();
    std::fs::write(root.join("App/OLD.DLL"), stub_program("OTW_Nothing")).unwrap();
    std::fs::write(root.join("App/WIDE.DLL"), stub_program_x64_for("OTW_Nothing", 2)).unwrap();
    let rundll32 = as_wow64_program(builtin_program("RUNDLL32.EXE").unwrap());
    let regsvr32 = as_wow64_program(builtin_program("REGSVR32.EXE").unwrap());
    for path in [b"C:\\WINDOWS\\SYSTEM\\RUNDLL32.EXE".as_slice(), b"RUNDLL32.EXE", b"C:\\WINDOWS\\SYSTEM32\\rundll32.exe"] {
        assert_eq!(builtin_program_for(path, b"rundll32 NT.DLL,Entry", b"C:\\App", false).as_ref(), Some(&rundll32));
        assert_eq!(builtin_program_for(path, br#"rundll32.exe "C:\App\NT.DLL",Entry a b"#, b"C:\\", false).as_ref(), Some(&rundll32));
        assert_eq!(builtin_program_for(path, b"rundll32 OLD.DLL,Entry", b"C:\\App", false), builtin_program("RUNDLL32.EXE"));
        assert_eq!(builtin_program_for(path, b"rundll32 shell32.dll,Control_RunDLL", b"C:\\App", false), builtin_program("RUNDLL32.EXE"));
    }
    assert_eq!(builtin_program_for(b"REGSVR32.EXE", br#"regsvr32 /s "C:\App\NT.DLL""#, b"C:\\", false).as_ref(), Some(&regsvr32));
    assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 /s OLD.DLL NT.DLL", b"C:\\App", true).as_ref(), Some(&regsvr32), "one of them");
    assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 /s OLD.DLL", b"C:\\App", false), builtin_program("REGSVR32.EXE"));
    assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 /s MISSING.DLL", b"C:\\App", false), builtin_program("REGSVR32.EXE"));
    // A 64-bit DLL still gets the 64-bit one.
    assert_eq!(builtin_program_for(b"REGSVR32.EXE", b"regsvr32 WIDE.DLL", b"C:\\App", false), Some(stub_program_x64_for("OTW_RegSvr32", 2)));
    // Other built-in programs are not looked into.
    assert_eq!(builtin_program_for(b"C:\\WINDOWS\\SYSTEM\\cmd.exe", b"cmd /c NT.DLL", b"C:\\App", false), builtin_program("CMD.EXE"));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

/// #535: System32's rundll32 is as wide as the DLL it is given: a
/// 32-bit one goes to SysWOW64's (a WOW64 process), as on Windows; a
/// 64-bit one, or one not found (a system DLL OTW provides), to the
/// 64-bit one.
#[test]
fn system32s_rundll32_is_as_wide_as_its_dll() {
    let root = crate::win32::crt::TestDir::drive("rundll32-width").kept();
    std::fs::create_dir_all(root.join("App")).unwrap();
    std::fs::write(root.join("App/WIDE.DLL"), stub_program_x64_for("OTW_Nothing", 2)).unwrap();
    std::fs::write(root.join("App/NARROW.DLL"), stub_program("OTW_Nothing")).unwrap();
    let rundll32 = b"C:\\WINDOWS\\SYSTEM\\rundll32.exe";
    assert_eq!(rundll32_dll(r#""C:\WINDOWS\SYSTEM\rundll32.exe" "C:\App\A B.dll",Entry x"#).as_deref(), Some("C:\\App\\A B.dll"));
    assert_eq!(rundll32_dll("rundll32 shell32.dll,Control_RunDLL desk.cpl").as_deref(), Some("shell32.dll"));
    assert_eq!(rundll32_dll("rundll32"), None);
    assert!(builtin_is64(rundll32, br#"rundll32 "C:\App\WIDE.DLL",Entry"#, b"C:\\", true));
    assert!(builtin_is64(rundll32, b"rundll32 WIDE.DLL,Entry", b"C:\\App", true));
    assert!(builtin_is64(rundll32, b"rundll32 shell32.dll,Control_RunDLL", b"C:\\App", true));
    assert!(!builtin_is64(rundll32, b"rundll32 NARROW.DLL,Entry", b"C:\\App", true));
    let narrow = builtin_program_for(rundll32, b"rundll32 NARROW.DLL,Entry", b"C:\\App", true).unwrap();
    assert_eq!(narrow, as_wow64_program(builtin_program("RUNDLL32.EXE").unwrap()));
    assert!(crate::win32::unicode::needs_nt(&crate::kernel::pe::PeImage::parse(narrow).unwrap()));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}
