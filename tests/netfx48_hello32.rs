//! A console program built for the .NET Framework 4.8 as a 32-bit one
//! (x86, and "Any CPU, prefer 32-bit") runs on the genuine framework's
//! 32-bit runtime (#444): it stays a 32-bit process (`kernel::clrimage`
//! leaves it alone), its entry stub jumps to MSCOREE's `_CorExeMain`,
//! which hands it to `Framework\v4.0.30319\mscoreei.dll`, and the 32-bit
//! runtime finds the 32-bit `*_clr0400.dll` in `SysWOW64`, past the 64-bit
//! ones in `SYSTEM32`.
//!
//! The drive is `tests/netfx48_hello.rs`'s (the .NET Framework is not
//! distributed with OTW), with the 32-bit side of Microsoft's offline
//! installer as well: `WINDOWS\Microsoft.NET\Framework\v4.0.30319`, the
//! 32-bit `*_clr0400.dll` in `WINDOWS\SysWOW64` (the installer's
//! `SystemFolder` files, where `System64Folder` has the 64-bit ones), and
//! the program of `netfx48_hello.rs` built with `<PlatformTarget>x86` as
//! `C:\apps\hello32\hello32.exe` and with `<Prefer32Bit>true` (Any CPU)
//! as `C:\apps\hellopref\hellopref.exe`, each with its `.config`.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{console, SharedState},
};

const PROGRAMS: [&str; 2] = ["hello32", "hellopref"];

fn drive() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join("otw-netfx48/C"));
    let found = std::env::var_os("OTW_NETFX48_C")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/netfx48/C")])
        .chain(home)
        .find(|dir| {
            dir.join("WINDOWS/Microsoft.NET/Framework/v4.0.30319/clr.dll").is_file()
                && dir.join("WINDOWS/SysWOW64/msvcr120_clr0400.dll").is_file()
                && PROGRAMS.iter().all(|name| dir.join(format!("apps/{name}/{name}.exe")).is_file())
        });
    if found.is_none() {
        eprintln!("skipping: no drive C: with the 32-bit .NET Framework 4.8 and apps\\hello32, apps\\hellopref");
    }
    found
}

/// Run `C:\apps\NAME\NAME.exe`: its exit code and what it printed.
fn run(name: &str) -> (u32, String) {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    NestedLauncher::new().install(&shared);
    let id = console::with(|s| {
        let id = s.create(name);
        s.attach(pid, id);
        id
    });
    let path = format!("C:\\apps\\{name}\\{name}.exe");
    let vm = Vm::from_drive(path.as_bytes(), format!("{name}.exe").as_bytes(), shared).expect("loads");
    let code = vm.run().expect("runs").exit_code;
    let text: String = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect::<Vec<_>>().join("\n")
    });
    (code, text)
}

#[test]
#[ignore = "needs the genuine .NET Framework 4.8 (32-bit side too) on a test drive; `make test-real`"]
fn a_32_bit_net_framework_console_program_prints_and_returns_its_exit_code() {
    let Some(drive) = drive() else {
        return;
    };
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    for name in PROGRAMS {
        let (code, text) = run(name);
        // Main's return value, and the 32-bit runtime's answer.
        assert_eq!(code, 42, "{name}: {text}");
        assert!(text.contains("Hello from .NET Framework 4.0.30319.42000 on 32-bit"), "{name}: {text}");
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
