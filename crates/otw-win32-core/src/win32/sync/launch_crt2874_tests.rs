//! What a child is given as its STARTUPINFO (#2874).
//!
//! An Electron renderer ended in its C runtime's start-up with
//! 0xC0000417 on the bare-metal kernel: right after GetStartupInfoW, with
//! no GetStdHandle after it. That is the start-up taking a block of
//! lpReserved2 whose count cannot be (`crt2874.c`, replayed below), and
//! Chromium gives none: its STARTUPINFOEX is in its heap above 4 GiB, and
//! CreateProcess read it only after it had looked for the program without
//! the process's lock. Another thread's call in that time made the call's
//! whole arguments its own, and the STARTUPINFO, the environment and
//! PROCESS_INFORMATION were then read and written at their low halves,
//! where Electron's image is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{slow, GuestMemoryAt, LaunchOptions, Launcher, LauncherSlot};

const WINDOWS: &str = include_str!("../testdata/crt2874-windows.txt");
const PID: u32 = 0x7A9;

thread_local! {
    static GIVEN: std::cell::RefCell<Vec<LaunchOptions>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records what each program it is asked to start is given.
struct Recorder;

impl Launcher for Recorder {
    fn start(&self, _parent: &ApiContext, _path: &[u8], _command_line: &[u8], _directory: &[u8], options: LaunchOptions) -> Result<u32, String> {
        GIVEN.with(|g| g.borrow_mut().push(options));
        Ok(PID)
    }
}

fn pointer(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    let bytes = value.to_le_bytes();
    let _ = memory.write_bytes_at(at, &bytes[..memory.ptr_size() as usize]);
}

fn wide(memory: &mut dyn GuestMemory, at: u64, text: &str) {
    let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes_at(at, &bytes);
}

/// STARTUPINFO's fields, for a 64-bit and a 32-bit program.
struct Layout {
    flags: u64,
    block_size: u64,
    block: u64,
    std_input: u64,
    list: u64,
}

fn layout(x64: bool) -> Layout {
    if x64 {
        Layout { flags: 60, block_size: 66, block: 72, std_input: 80, list: 104 }
    } else {
        Layout { flags: 44, block_size: 50, block: 52, std_input: 56, list: 68 }
    }
}

/// CreateProcessW, or CreateProcessAsUserW with the caller's own token,
/// of a program whose STARTUPINFOEX, environment, strings and
/// PROCESS_INFORMATION are where Chromium has them (its heap, above
/// 4 GiB in a 64-bit program), while another thread makes a call of its
/// own during the search for the program's file.
fn starts_with_what_it_was_given(x64: bool, as_user: bool) {
    let root = crate::win32::crt::TestDir::drive(&format!("crt2874-{}-{as_user}", if x64 { 64 } else { 32 })).kept();
    let program = crate::win32::crt::host_path(b"C:\\electron\\electron.exe").unwrap();
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    std::fs::write(program, b"MZ").unwrap();
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.needs_nt = true;
        shared.launcher = LauncherSlot(Some(std::rc::Rc::new(Recorder)));
        shared.program_path = b"C:\\electron\\electron.exe".to_vec();
        shared.current_dir = b"C:\\electron".to_vec();
    }
    let mut memory: Box<dyn GuestMemory> = if x64 { Box::new(High::new()) } else { Box::new(Sparse::new(4)) };
    let m = memory.as_mut();
    let width = u64::from(m.ptr_size());
    let fields = layout(x64);
    let base: u64 = if x64 { 0x1984_0000_0000 } else { 0x0010_0000 };
    let (application, line, desktop, info, list, handles, environment, out) =
        (base + 0x100, base + 0x400, base + 0x800, base + 0x1000, base + 0x2000, base + 0x3000, base + 0x4000, base + 0x5000);
    wide(m, application, "C:\\electron\\electron.exe");
    wide(m, line, "\"C:\\electron\\electron.exe\" --type=renderer --enable-sandbox");
    wide(m, desktop, "WinSta0\\Default");
    // STARTUPINFOEX: STARTF_FORCEOFFFEEDBACK and STARTF_USESTDHANDLES, no
    // block of lpReserved2, a list of handles to inherit.
    let _ = m.write_bytes_at(info, &(fields.list as u32 + width as u32).to_le_bytes());
    pointer(m, info + 2 * width, desktop);
    let _ = m.write_bytes_at(info + fields.flags, &0x180u32.to_le_bytes());
    pointer(m, info + fields.std_input + width, 0x44);
    pointer(m, info + fields.std_input + 2 * width, 0x48);
    pointer(m, info + fields.list, list);
    let _ = m.write_bytes_at(list, &[0x4C57_544Fu32.to_le_bytes(), 1u32.to_le_bytes()].concat());
    for (offset, value) in [(8, 0x2_0002), (16, handles), (24, 2 * width)] {
        let _ = m.write_bytes_at(list + offset, &value.to_le_bytes());
    }
    pointer(m, handles, 0x44);
    pointer(m, handles + width, 0x48);
    wide(m, environment, "A=1");
    let _ = m.write_bytes_at(environment + 8, &[0, 0]);
    if x64 {
        // At the low halves of the STARTUPINFO and the environment: the
        // image's bytes, which read as a block of 0x40 bytes with a count
        // no C runtime takes, and as another environment.
        let _ = m.write_bytes(0x1000 + 66, &0x40u16.to_le_bytes());
        let _ = m.write_bytes(0x1000 + 72, &0x6000u64.to_le_bytes());
        let _ = m.write_bytes(0x6000, &[0x7F; 0x40]);
        wide(m, 0x4000, "B=2");
        let _ = m.write_bytes(0x4008, &[0, 0]);
    }
    // (inherit, CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT.)
    let create = [application, line, 0, 0, 1, 0x8_0400, environment, 0, info, out];
    let (dll, name, whole): (&str, &str, Vec<u64>) = if as_user {
        ("ADVAPI32.dll", "CreateProcessAsUserW", [&[0u64][..], &create[..]].concat())
    } else {
        ("KERNEL32.dll", "CreateProcessW", create.to_vec())
    };
    let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
    let args = if x64 { Args::new(whole, true) } else { Args::narrow(&narrow) };
    // As the bare-metal kernel has the process: a lock, given up for the
    // search; another thread takes it meanwhile for a call of its own
    // and is still in that call when this one goes on.
    let (_hold, _file) = slow::testing::enter(&ctx, name);
    let ran = std::rc::Rc::new(std::cell::Cell::new(false));
    let (other, meanwhile) = (ctx.clone(), ran.clone());
    slow::meanwhile(move || {
        if x64 {
            crate::win32::x64::another_threads_call(&other, &[0x7_0000_0000, 0xFFFF_FFFF]);
        }
        meanwhile.set(true);
    });
    GIVEN.with(|g| g.borrow_mut().clear());
    let outcome = SystemCalls::call(&ctx, m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} not handled"));
    assert_eq!(outcome.value, 1, "{name}, last error {}", ctx.shared.borrow().last_error);
    assert!(ran.get(), "the search ran, and another thread's call in it");
    assert!(slow::take_released().contains(&true), "without the lock");
    let options = GIVEN.with(|g| g.borrow_mut().pop()).expect("started");
    assert_eq!(options.crt_block, None, "{name}: no block of lpReserved2");
    assert_eq!(options.std_handles, Some([0, 0x44, 0x48]), "{name}");
    assert_eq!(options.handles, Some(vec![0x44, 0x48]), "{name}");
    assert_eq!(options.environment, Some(vec![String::from("A=1")]), "{name}");
    assert_eq!(options.sandbox.desktop.as_deref(), Some("WinSta0\\Default"), "{name}");
    assert!(options.inherit);
    // PROCESS_INFORMATION where the program has it: dwProcessId.
    assert_eq!(m.read_bytes_at(out + 2 * width, 4), Some(PID.to_le_bytes().to_vec()), "{name}");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn create_process_reads_its_startupinfo_where_it_is_after_work_without_the_lock() {
    for x64 in [true, false] {
        for as_user in [false, true] {
            starts_with_what_it_was_given(x64, as_user);
        }
    }
}

/// A row of `crt2874-windows.txt`.
struct Row {
    name: &'static str,
    /// cbReserved2 as the child finds it: x64, x86.
    sizes: [u16; 2],
    /// Its first bytes.
    bytes: Vec<u8>,
    /// dwFlags as the child finds it.
    flags: u32,
    /// The child with a C runtime in it, and with the UCRT DLL: `runs:..`
    /// or what its start-up ended it with.
    crt: [&'static str; 2],
    leaf: &'static str,
}

fn rows() -> Vec<Row> {
    WINDOWS
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split(" | ").collect();
            let bytes = match fields[3] {
                "-" => Vec::new(),
                hex => (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect(),
            };
            let flags = u32::from_str_radix(fields[4], 16).unwrap();
            Row { name: fields[0], sizes: [fields[1].parse().unwrap(), fields[2].parse().unwrap()], bytes, flags, crt: [fields[5], fields[6]], leaf: fields[7] }
        })
        .collect()
}

/// What the probe's parent gave in a case: the block's size, and whether
/// a pointer.
fn given(name: &str, width: u16) -> (u16, bool) {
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

fn kernel_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let narrow: Vec<u32> = args.iter().map(|&v| v as u32).collect();
    let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&narrow) };
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn std_handles_in_startup_info(memory: &mut dyn GuestMemory, at: u64, fields: &Layout) -> [u64; 3] {
    let width = u64::from(memory.ptr_size());
    [0, 1, 2].map(|i| memory.read_ptr_at(at + fields.std_input + i * width).unwrap())
}

/// Each kind of block goes to the child as it came, whatever its count
/// (the child's GetStartupInfoA and W give its size and bytes); a pointer
/// with no size is none; STARTF_USESTDHANDLES and the handles it gave go
/// to the child's GetStartupInfoA and W (#2906); a child's own child
/// started with an empty STARTUPINFO gets none of either; and the counts
/// that end a C runtime's start-up on Windows are the ones OTW says do,
/// in the line it logs for a program that ends with 0xC0000417.
#[test]
fn a_child_gets_the_block_as_it_came_as_on_windows() {
    let root = crate::win32::crt::TestDir::drive("crt2874-replay").kept();
    let fd3 = root.join("fd3.txt");
    std::fs::write(&fd3, b"").unwrap();
    let rows = rows();
    assert_eq!(rows.len(), 24);
    for (index, x64) in [true, false].into_iter().enumerate() {
        let fields = layout(x64);
        let width: u16 = if x64 { 8 } else { 4 };
        let ctx = super::thread_tests::context(x64, true);
        let file = {
            let mut shared = ctx.shared.borrow_mut();
            let handle = shared.alloc_kernel_handle().unwrap();
            shared.files.insert(handle, std::fs::File::open(&fd3).unwrap().into());
            shared.file_paths.insert(handle, b"C:\\fd3.txt".to_vec());
            shared.own_inheritable.insert(handle);
            handle
        };
        for row in &rows {
            let (size, set) = given(row.name, width);
            let inherit = matches!(row.name, "fits-inherited" | "std-handles" | "hop-fits" | "hop-countmax" | "hop-std");
            let use_std = matches!(row.name, "std-handles" | "hop-std");
            // Under WOW64 a block of 65535 bytes whose count fits it comes
            // out shorter (65535 and four more bytes a handle, cut to 16
            // bits); OTW gives a 32-bit program's as it gives a 64-bit
            // one's, whole.
            let wrapped = !x64 && row.sizes[index] != size;
            assert!(row.sizes[index] == size || (wrapped && size == 65535), "{}: the block's size", row.name);
            let mut memory = Sparse::new(u32::from(width));
            let mut block = row.bytes.clone();
            block.resize(usize::from(size).max(16), 0);
            let _ = memory.write_bytes(0x4000, &block);
            let _ = memory.write_bytes(0x2000 + fields.block_size as u32, &size.to_le_bytes());
            pointer(&mut memory, 0x2000 + fields.block, if set { 0x4000 } else { 0 });
            if use_std {
                let _ = memory.write_bytes(0x2000 + fields.flags as u32, &0x100u32.to_le_bytes());
                pointer(&mut memory, 0x2000 + fields.std_input + u64::from(width), u64::from(file));
                pointer(&mut memory, 0x2000 + fields.std_input + 2 * u64::from(width), u64::from(file));
            }
            let options = launch_options(&ctx, &mut memory, &[0, 0, 0, 0, u32::from(inherit), 0, 0, 0, 0x2000, 0], true);
            assert_eq!(options.crt_block.as_deref(), (size != 0).then(|| &block[..usize::from(size)]), "{}", row.name);
            assert_eq!(options.std_handles, use_std.then_some([0, file, file]), "{}", row.name);
            // On Windows a C runtime's start-up ended the child, or not.
            let ended = row.crt.map(|crt| crt == "c0000409");
            if let (Some(block), false) = (&options.crt_block, row.crt.contains(&"varies") || row.crt.contains(&"-")) {
                assert_eq!(crt_block_ends_start_up(block), Some(ended[0]), "{}", row.name);
                assert_eq!(ended[0], ended[1], "{}: in the program and as the DLL", row.name);
            }
            // The child.
            let mut child = crate::win32::spawn::prepare(&ctx, b"C:\\Apps\\tool.exe", b"tool.exe", b"", options.clone(), false);
            let child = ApiContext { shared: child.state(), ..ApiContext::default() };
            child.shared.borrow_mut().x64 = x64;
            let mut memory: Box<dyn GuestMemory> = if x64 { Box::new(High::new()) } else { Box::new(Sparse::new(4)) };
            let m = memory.as_mut();
            let info_at = if x64 { 0x1984_0000_3000 } else { 0x3000 };
            for name in ["GetStartupInfoA", "GetStartupInfoW"] {
                let _ = m.write_bytes_at(info_at, &[0xEE; 104]);
                kernel_call(&child, m, name, &[info_at]);
                assert_eq!(m.read_u32_at(info_at), Some(if x64 { 104 } else { 68 }), "{}: {name} cb", row.name);
                assert_eq!(m.read_u32_at(info_at + fields.flags), Some(row.flags), "{}: {name} dwFlags", row.name);
                let found = m.read_bytes_at(info_at + fields.block_size, 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
                assert_eq!(found, Some(size), "{}: {name} cbReserved2", row.name);
                let at = m.read_ptr_at(info_at + fields.block).unwrap();
                assert_eq!(at != 0, size != 0, "{}: {name} lpReserved2", row.name);
                if size != 0 {
                    let shown = row.bytes.len().min(usize::from(size));
                    assert_eq!(m.read_bytes_at(at, shown).as_deref(), Some(&row.bytes[..shown]), "{}: {name}", row.name);
                }
                let expected_std = if use_std { [0, u64::from(file), u64::from(file)] } else { [0; 3] };
                assert_eq!(std_handles_in_startup_info(m, info_at, &fields), expected_std, "{}: {name} info-std", row.name);
            }
            if use_std {
                // `info-std=null,type1,type1 std=null,type1,type1`
                let std = [-10i32, -11, -12].map(|which| kernel_call(&child, m, "GetStdHandle", &[which as u32 as u64]));
                assert_eq!(std, [0, file, file], "{}: GetStdHandle", row.name);
                assert_eq!(kernel_call(&child, m, "GetFileType", &[u64::from(file)]), 1, "{}: FILE_TYPE_DISK", row.name);
            }
            // The line for a program its C runtime ended.
            let note = startup_note(&child);
            assert!(note.starts_with(&format!("[crt] process {:#x} ({}-bit) was started with ", child.shared.borrow().pid, if x64 { 64 } else { 32 })), "{note}");
            assert_eq!(note.contains("no lpReserved2 block"), size == 0, "{note}");
            let ends = options.crt_block.as_deref().and_then(crt_block_ends_start_up) == Some(true);
            assert_eq!(note.contains("which ends a C runtime's start-up"), ends, "{}: {note}", row.name);
            assert_eq!(note.contains("read past its end"), size == 2, "{note}");
            // Its own child, started with an empty STARTUPINFO and handles
            // inherited (`crt2874n.c`'s `hop` -> `leaf`).
            if row.leaf != "-" {
                let parts: Vec<&str> = row.leaf.split(':').collect();
                assert_eq!(parts[0], "leaf");
                let leaf_size: u16 = parts[1].parse().unwrap();
                let leaf_flags = u32::from_str_radix(parts[2], 16).unwrap();
                let mut parent_mem = Sparse::new(u32::from(width));
                let leaf_options = launch_options(&child, &mut parent_mem, &[0, 0, 0, 0, 1, 0, 0, 0, 0x2000, 0], true);
                assert_eq!(leaf_options.crt_block, None, "{}", row.name);
                assert_eq!(leaf_options.std_handles, None, "{}", row.name);
                let mut leaf = crate::win32::spawn::prepare(&child, b"C:\\Apps\\tool.exe", b"tool.exe", b"", leaf_options, false);
                let leaf = ApiContext { shared: leaf.state(), ..ApiContext::default() };
                leaf.shared.borrow_mut().x64 = x64;
                let mut leaf_mem = Sparse::new(u32::from(width));
                for name in ["GetStartupInfoA", "GetStartupInfoW"] {
                    let _ = leaf_mem.write_bytes(0x3000, &[0xEE; 104]);
                    kernel_call(&leaf, &mut leaf_mem, name, &[0x3000]);
                    let found = leaf_mem.read_bytes(0x3000 + fields.block_size as u32, 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
                    assert_eq!(found, Some(leaf_size), "{}: leaf {name} cbReserved2", row.name);
                    assert_eq!(leaf_mem.read_ptr(0x3000 + fields.block as u32), Some(0), "{}: leaf {name} lpReserved2", row.name);
                    assert_eq!(leaf_mem.read_u32(0x3000 + fields.flags as u32), Some(leaf_flags), "{}: leaf {name} dwFlags", row.name);
                    assert_eq!(std_handles_in_startup_info(&mut leaf_mem, 0x3000, &fields), [0; 3], "{}: leaf {name} info-std", row.name);
                }
                if use_std {
                    // `leaf: ... info-std=null,null,null std=null,type1,type1`
                    let std = [-10i32, -11, -12].map(|which| kernel_call(&leaf, &mut leaf_mem, "GetStdHandle", &[which as u32 as u64]));
                    assert_eq!(std, [0, file, file], "{}: leaf GetStdHandle", row.name);
                    assert_eq!(kernel_call(&leaf, &mut leaf_mem, "GetFileType", &[u64::from(file)]), 1, "{}: leaf FILE_TYPE_DISK", row.name);
                }
            }
        }
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

/// When STARTUPINFO combines STARTF_USESTDHANDLES with STARTF_USESHOWWINDOW
/// and STARTF_TITLEISLINKNAME (and `peb1999.c`'s full STARTUPINFO), both
/// GetStartupInfoA/W and PEB.ProcessParameters.WindowFlags keep all of them.
#[test]
fn startupinfo_std_handles_compose_with_show_link_and_process_parameters() {
    let root = crate::win32::crt::TestDir::drive("crt2874-compose").kept();
    for x64 in [false, true] {
        let fields = layout(x64);
        let parent = super::thread_tests::context(x64, true);
        let (in_h, out_h) = {
            let mut shared = parent.shared.borrow_mut();
            let a = shared.alloc_kernel_handle().unwrap();
            let b = shared.alloc_kernel_handle().unwrap();
            (a, b)
        };
        let options = LaunchOptions {
            inherit: true,
            std_handles: Some([in_h, out_h, 0]),
            show: Some(7),
            link: Some(String::from("C:\\Apps\\Tool.lnk")),
            ..Default::default()
        };
        let mut child = crate::win32::spawn::prepare(&parent, b"C:\\Apps\\tool.exe", b"tool.exe", b"C:\\", options, false);
        let child = ApiContext { shared: child.state(), ..ApiContext::default() };
        {
            let mut shared = child.shared.borrow_mut();
            shared.x64 = x64;
            shared.needs_nt = true;
        }
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        let peb = 0x7FFD_E000u32;
        let tib = m.current_tib();
        if x64 {
            m.write_u64(tib + 0x60, u64::from(peb)).unwrap();
        } else {
            m.write_u32(tib + 0x30, peb).unwrap();
        }
        crate::win32::procparams::install(&child, &mut m);
        let params = m.read_ptr(peb + crate::win32::procparams::peb_offsets(x64).0).unwrap() as u32;
        let params_layout = crate::win32::procparams::Layout { x64 };
        let expected_flags = STARTF_USESHOWWINDOW | STARTF_USESTDHANDLES | STARTF_TITLEISLINKNAME;
        assert_eq!(m.read_u32(params + params_layout.window_flags()), Some(expected_flags), "x64 {x64}: WindowFlags");
        for name in ["GetStartupInfoA", "GetStartupInfoW"] {
            kernel_call(&child, &mut m, name, &[0x3000]);
            assert_eq!(m.read_u32(0x3000 + fields.flags as u32), Some(expected_flags), "x64 {x64}: {name} dwFlags");
            assert_eq!(std_handles_in_startup_info(&mut m, 0x3000, &fields), [u64::from(in_h), u64::from(out_h), 0], "x64 {x64}: {name}");
        }
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&root);
}

/// The line names the count and the first bytes, the standard handles and
/// whether STARTUPINFO gave them.
#[test]
fn the_line_for_an_ended_c_runtime_says_what_the_process_was_given() {
    let ctx = ApiContext::default();
    let pid = ctx.shared.borrow().pid;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.startup_crt_block = Some([&0x7F7F_7F7Fu32.to_le_bytes()[..], &[0xAB; 60]].concat());
        shared.std_handles = [0, 0x44, 0x48];
        shared.std_none = [true, false, false];
        shared.std_given = true;
        shared.startup_show = Some(5);
    }
    assert_eq!(
        startup_note(&ctx),
        format!(
            "[crt] process {pid:#x} (64-bit) was started with an lpReserved2 block of 64 bytes, count 2139062143, which ends a C runtime's start-up, \
             first bytes 7f7f7f7fabababababababababababab; standard handles [0, 44, 48], none [true, false, false], from STARTUPINFO true; show Some(5)"
        )
    );
    ctx.shared.borrow_mut().startup_crt_block = Some(vec![4, 0, 0, 0, 0, 0, 0, 1]);
    assert!(startup_note(&ctx).contains("an lpReserved2 block of 8 bytes, count 4, first bytes 0400000000000001;"));
}
