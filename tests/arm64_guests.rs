//! Host integration tests running native 64-bit ARM64 Windows (`0xAA64` PE32+)
//! guests and `app-center.exe` on Unicorn `Arch::ARM64`.

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::Once,
};

#[path = "common/drive.rs"]
mod drive;

use otw_vm::{
    kernel::pe::{PeArch, PeImage},
    session::Session,
    vm::{companion_modules, NestedLauncher, Vm},
    win32::{werfault, GuestMessage, SharedState},
};

const WM_CLOSE: u32 = 0x0010;

/// The shell the build scripts run in. On Windows a bare `bash` is found in
/// System32 first, and that one is WSL's (which has no Linux installed on
/// the CI runners): Git's bash is the one the scripts are written for.
fn bash() -> Command {
    if let Some(bash) = std::env::var_os("OTW_BASH") {
        return Command::new(bash);
    }
    if cfg!(windows) {
        let git = Path::new(r"C:\Program Files\Git\bin\bash.exe");
        if git.is_file() {
            return Command::new(git);
        }
    }
    Command::new("bash")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn ensure_arm64_guests() -> PathBuf {
    static BUILD: Once = Once::new();
    let root = repo_root();
    let out = root.join("target/os/guests-aarch64");
    BUILD.call_once(|| {
        let needed = [
            "HELLO64.EXE",
            "SEH64.EXE",
            "THREADS64.EXE",
            "GLTRI.EXE",
            "FONTS.EXE",
            "DEPNX.EXE",
            "NULLCB.EXE",
            "SPAWN.EXE",
        ];
        // Rebuilt when their sources change, not only when they are missing:
        // CI restores `target/` from its cache, and a GLTRI.EXE built before
        // gltri.c accepted a 2.1 context exited at once with 102.
        let stamp = out.join("sources.stamp");
        let sources = sources_hash(&root);
        let built = fs::read_to_string(&stamp).is_ok_and(|s| s.trim() == sources);
        if built && needed.iter().all(|name| out.join(name).is_file()) {
            return;
        }
        let status = bash()
            .arg(root.join("scripts/build-arm64-guests.sh"))
            .arg(&out)
            .status()
            .expect("invoke scripts/build-arm64-guests.sh");
        assert!(status.success(), "scripts/build-arm64-guests.sh failed: {status}");
        fs::write(&stamp, &sources).expect("write the ARM64 guests' source stamp");
    });
    out
}

/// A hash of what the ARM64 guests are built from: the build script and
/// every C source and header in `scripts/guests`.
fn sources_hash(root: &Path) -> String {
    let mut files = vec![root.join("scripts/build-arm64-guests.sh")];
    let guests = root.join("scripts/guests");
    let mut sources: Vec<PathBuf> = fs::read_dir(&guests)
        .unwrap_or_else(|e| panic!("read {}: {e}", guests.display()))
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "c" || ext == "h"))
        .collect();
    sources.sort();
    files.extend(sources);
    // FNV-1a over each file's name and contents (stable across runs and
    // Rust versions, unlike DefaultHasher).
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for file in files {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bytes = fs::read(&file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        for byte in name.bytes().chain([0]).chain(bytes) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn ensure_arm64_app_center() -> PathBuf {
    static BUILD: Once = Once::new();
    let root = repo_root();
    let dir = root.join("apps/app-center/target/aarch64-pc-windows-gnullvm/release");
    BUILD.call_once(|| {
        if dir.join("app-center.exe").is_file() && dir.join("libunwind.dll").is_file() {
            return;
        }
        let status = bash()
            .arg(root.join("scripts/build-app-center.sh"))
            .env("ARCH", "aarch64")
            .status()
            .expect("invoke scripts/build-app-center.sh");
        assert!(status.success(), "scripts/build-app-center.sh failed: {status}");
    });
    dir
}

fn load_guest(name: &str) -> PeImage {
    let path = ensure_arm64_guests().join(name);
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let image = PeImage::parse(bytes).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    assert_eq!(image.arch(), Some(PeArch::Arm64), "{name} must be ARM64 PE32+");
    assert!(image.is_arm64());
    image
}

fn capture_stdout_file(tag: &str, shared: &Rc<RefCell<SharedState>>) -> PathBuf {
    let path = std::env::temp_dir().join(format!("otw-arm64-{tag}-{}.out", std::process::id()));
    let _ = fs::remove_file(&path);
    let file = fs::File::create(&path).expect("create stdout capture file");
    let mut state = shared.borrow_mut();
    let handle = 0x540;
    state.files.insert(handle, file.into());
    state.std_handles[1] = handle;
    path
}

/// How the session's programs ended, for a test whose program is gone.
fn ended(session: &Session) -> String {
    let exits: Vec<String> = session
        .take_exits()
        .iter()
        .map(|exit| match &exit.result {
            Ok(result) => format!("{} exited with {:#x} after {} API calls", exit.name, result.exit_code, result.api_calls),
            Err(error) => format!("{} failed: {error}", exit.name),
        })
        .collect();
    if exits.is_empty() { "no exit recorded".into() } else { exits.join("; ") }
}

fn init_env() {
    drive::own("arm64");
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        std::env::set_var("OTW_HOST_CLIPBOARD", "0");
        std::env::set_var("OTW_PARALLEL_THREADS", "1");
    });
}

#[test]
fn hello64_arm64_relocates_prints_and_shows_messagebox() {
    init_env();
    let image = load_guest("HELLO64.EXE");
    assert_eq!(image.preferred_base, 0x1_4000_0000);
    assert_eq!(image.image_base, 0x0040_0000, "ARM64 PE32+ relocated below 4 GiB");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let out_path = capture_stdout_file("hello64", &shared);
    let vm = Vm::with_modules_shared(
        vec![("HELLO64.EXE".to_owned(), image)],
        shared,
        "HELLO64.EXE".to_owned(),
    )
    .expect("map HELLO64.EXE");
    let result = vm.run().expect("run HELLO64.EXE");
    let stdout = fs::read_to_string(&out_path).unwrap_or_default();
    let _ = fs::remove_file(&out_path);

    assert_eq!(stdout, "Hello from a 64-bit program on OTW!\r\n");
    assert_eq!(result.exit_code, 41);
}

#[test]
fn seh64_arm64_unwinds_software_and_hardware_exceptions() {
    init_env();
    let image = load_guest("SEH64.EXE");
    let vm = Vm::new(image).expect("map SEH64.EXE");
    let result = vm.run().expect("run SEH64.EXE");
    assert_eq!(result.exit_code, 0x1234);
}

#[test]
fn threads64_arm64_runs_parallel_threads() {
    init_env();
    let image = load_guest("THREADS64.EXE");
    let vm = Vm::new(image).expect("map THREADS64.EXE");
    let result = vm.run().expect("run THREADS64.EXE");
    assert_eq!(result.exit_code, 0);
}

#[test]
fn gltri_and_fonts_arm64_render_frames() {
    init_env();

    // 1. GLTRI.EXE: OpenGL triangle & quads rendered via AAPCS64 float/double ABI.
    {
        let gltri = load_guest("GLTRI.EXE");
        let session = Session::new();
        let pid = session
            .spawn("GLTRI.EXE", (1024, 700), move |shared| {
                shared.borrow_mut().gui.script =
                    Some(["w 2"].into_iter().map(String::from).collect());
                Vm::with_modules_shared(
                    vec![("GLTRI.EXE".to_owned(), gltri)],
                    shared,
                    "GLTRI.EXE".to_owned(),
                )
                .map_err(|e| e.to_string())
            })
            .expect("spawn GLTRI.EXE");
        for _ in 0..8 {
            session.run_programs();
        }
        let program = session.program(pid).unwrap_or_else(|| panic!("GLTRI.EXE is not running: {}", ended(&session)));
        let hwnd = {
            let shared = program.shared.borrow();
            let window = shared
                .gui
                .windows
                .iter()
                .find(|w| w.title == "OpenGL test")
                .expect("OpenGL test window");
            let surface = shared.gdi.surfaces.get(&window.hwnd).expect("GLTRI surface");
            let non_black = surface.pixels.iter().filter(|&&p| (p & 0xFF_FFFF) != 0).count();
            assert!(non_black > 1000, "GLTRI non-black pixels: {non_black}");
            let count = |rgb: u32| surface.pixels.iter().filter(|&&p| p == rgb).count();
            for (what, rgb) in [
                ("clear", 0x00_0080),
                ("yellow", 0xFF_FF00),
                ("white", 0xFF_FFFF),
                ("magenta", 0xFF_00FF),
                ("green", 0x00_FF00),
            ] {
                assert!(count(rgb) > 20, "GLTRI {what} ({rgb:06x}): {}", count(rgb));
            }
            window.hwnd
        };
        program.shared.borrow_mut().gui.enqueue(GuestMessage {
            hwnd,
            message: WM_CLOSE,
            wparam: 0,
            lparam: 0,
        });
        for _ in 0..8 {
            session.run_programs();
        }
        let exits = session.take_exits();
        assert_eq!(exits.len(), 1);
        assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0));
    }

    // 2. FONTS.EXE: GDI TrueType glyph rendering on ARM64.
    {
        let fonts = load_guest("FONTS.EXE");
        let session = Session::new();
        let pid = session
            .spawn("FONTS.EXE", (1024, 768), move |shared| {
                shared.borrow_mut().gui.script =
                    Some(["w 2"].into_iter().map(String::from).collect());
                Vm::with_modules_shared(
                    vec![("FONTS.EXE".to_owned(), fonts)],
                    shared,
                    "FONTS.EXE".to_owned(),
                )
                .map_err(|e| e.to_string())
            })
            .expect("spawn FONTS.EXE");
        for _ in 0..8 {
            session.run_programs();
        }
        let program = session.program(pid).unwrap_or_else(|| panic!("FONTS.EXE is not running: {}", ended(&session)));
        {
            let shared = program.shared.borrow();
            let window = shared
                .gui
                .windows
                .iter()
                .find(|w| w.title == "Fonts")
                .expect("Fonts window");
            let surface = shared.gdi.surfaces.get(&window.hwnd).expect("Fonts surface");
            let non_black = surface.pixels.iter().filter(|&&p| (p & 0xFF_FFFF) != 0).count();
            assert!(non_black > 10_000, "FONTS non-black pixels: {non_black}");
        }
        {
            let mut shared = program.shared.borrow_mut();
            shared.gui.quit = true;
            shared.gui.quit_code = 0;
        }
        for _ in 0..8 {
            session.run_programs();
        }
        let exits = session.take_exits();
        assert_eq!(exits.len(), 1);
        assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0));
    }
}

/// The crash reports are kept by process id, which every program of this
/// test binary has the same of: one program that may crash at a time, its
/// report taken when it ends.
static CRASHING: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn depnx_arm64_blocks_executing_heap_data() {
    let _one = CRASHING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    init_env();
    let depnx = load_guest("DEPNX.EXE");
    assert!(depnx.wants_dep());
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![("DEPNX.EXE".to_owned(), depnx)], shared.clone(), "DEPNX.EXE".to_owned())
        .expect("map DEPNX.EXE");
    let result = vm.run().expect("DEPNX.EXE terminates via unhandled DEP fault");
    assert_eq!(result.exit_code, 0xC000_0005);
    let pid = shared.borrow().pid;
    let crash = werfault::take(pid).expect("the DEP fault reported");
    assert_eq!(crash.code, 0xC000_0005);
}

/// NULLCB.EXE for ARM64 (scripts/guests/nullcb.c, #560): the system calls
/// back through a function pointer of 0 from EnumThreadWindows, with
/// `arguments`. Its exit code and the crash reported for it.
fn run_nullcb(arguments: &'static str) -> (u32, Option<werfault::Crash>) {
    let _one = CRASHING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    init_env();
    let exe = fs::read(ensure_arm64_guests().join("NULLCB.EXE")).expect("read NULLCB.EXE");
    let drive = drive::own("arm64");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW").join("NULLCB.EXE"), exe).unwrap();
    let (ended, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        NestedLauncher::new().install(&shared);
        let program = "C:\\OTW\\NULLCB.EXE";
        let line = format!("{program} {arguments}");
        let vm = Vm::from_drive(program.as_bytes(), line.trim_end().as_bytes(), shared.clone()).expect("loads");
        let code = vm.run().map(|r| r.exit_code).map_err(|e| format!("{e:?}"));
        let pid = shared.borrow().pid;
        let _ = ended.send(code.map(|code| (code, werfault::take(pid))));
    });
    end.recv_timeout(std::time::Duration::from_secs(60)).expect("ends").expect("runs to its end")
}

/// SPAWN.EXE for ARM64 (scripts/guests/arm64_suite.c) run from C:\OTW
/// with the last letter `mode`, threads on CPUs of their own: its exit
/// code.
fn run_spawn(mode: &'static str) -> u32 {
    init_env();
    let exe = fs::read(ensure_arm64_guests().join("SPAWN.EXE")).expect("read SPAWN.EXE");
    let drive = drive::own("arm64");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW").join("SPAWN.EXE"), exe).unwrap();
    let (ended, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        NestedLauncher::new().install(&shared);
        let program = "C:\\OTW\\SPAWN.EXE";
        let line = format!("{program} {mode}");
        let vm = Vm::from_drive(program.as_bytes(), line.as_bytes(), shared).expect("loads");
        let _ = ended.send(vm.run().map(|r| r.exit_code).map_err(|e| format!("{e:?}")));
    });
    end.recv_timeout(std::time::Duration::from_secs(60)).expect("ends").expect("runs to its end")
}

#[test]
fn spawn_arm64_the_process_goes_on_after_its_first_thread_ends() {
    // #594: `e` ends its first thread with ExitThread while another runs,
    // which returns 0x59; `m` and `n` have another thread end the first
    // (sleeping, or in its own code) with TerminateThread, which then
    // returns 0x5A: the process ends with its last thread's code.
    assert_eq!(run_spawn("e"), 0x59);
    assert_eq!(run_spawn("m"), 0x5A);
    assert_eq!(run_spawn("n"), 0x5A);
}

#[test]
fn spawn_arm64_terminate_thread_ends_a_thread_of_its_own_in_its_calls() {
    // #595: `q` ends its second thread (GetTickCount and Sleep again and
    // again) with TerminateThread(handle, 46) and exits with its code.
    assert_eq!(run_spawn("q"), 46);
}

#[test]
fn nullcb_arm64_a_callback_through_0_is_an_access_violation_the_program_handles() {
    // A vectored handler mends it, an __except two frames above
    // EnumThreadWindows takes it (the walk crossing the callback level,
    // #560), the same while handlers catch exceptions of their own.
    let (code, crash) = run_nullcb("");
    assert_eq!(code, 0, "100 * first failed check + failed checks");
    assert!(crash.is_none(), "{crash:?}");
}

#[test]
fn nullcb_arm64_a_callback_through_0_nobody_handles_is_reported() {
    let (code, crash) = run_nullcb("crash");
    assert_eq!(code, 0xC000_0005);
    let crash = crash.expect("reported");
    assert_eq!((crash.program.as_str(), crash.code, crash.address), ("NULLCB.EXE", 0xC000_0005, 0));
    assert!(crash.dump.is_some(), "{crash:?}");
}

#[test]
fn app_center_cli_arm64_prints_help() {
    init_env();
    let dir = ensure_arm64_app_center();
    let exe_path = dir.join("app-center.exe");
    let exe_bytes = fs::read(&exe_path).expect("read app-center.exe");
    let exe_image = PeImage::parse(exe_bytes).expect("parse app-center.exe");
    assert!(exe_image.is_arm64());

    let unwind_bytes = fs::read(dir.join("libunwind.dll")).expect("read libunwind.dll");
    let unwind_image = PeImage::parse(unwind_bytes).expect("parse libunwind.dll");
    assert!(unwind_image.is_arm64(), "libunwind.dll must be ARM64 PE32+");

    let mut inputs = vec![("app-center.exe".to_owned(), exe_image)];
    for (dll_name, _, dll_bytes) in companion_modules(Path::new(&exe_path), &inputs[0].1) {
        let dll = PeImage::parse(dll_bytes)
            .unwrap_or_else(|e| panic!("parse companion {dll_name}: {e}"));
        assert!(dll.is_arm64(), "companion {dll_name} must be ARM64");
        inputs.push((dll_name, dll));
    }

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let out_path = capture_stdout_file("app-center-help", &shared);
    let vm = Vm::with_modules_shared(
        inputs,
        shared,
        "\"C:\\WINDOWS\\SYSTEM32\\app-center.exe\" --help".to_owned(),
    )
    .expect("map app-center.exe");
    vm.set_program_path(b"C:\\WINDOWS\\SYSTEM32\\app-center.exe");

    let result = vm.run().expect("run app-center.exe --help");
    let stdout = fs::read_to_string(&out_path).unwrap_or_default();
    let _ = fs::remove_file(&out_path);

    assert_eq!(result.exit_code, 0);
    assert!(stdout.contains("Usage:"), "expected usage in stdout, got: {stdout:?}");
    assert!(stdout.contains("app-center search"), "expected subcommands in stdout, got: {stdout:?}");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
