//! A console program built for the .NET Framework 4.8 (AnyCPU) runs on
//! the genuine framework (#57): Windows' way of starting it (a 64-bit
//! process, `kernel::clrimage`), MSCOREE handing it to the framework's
//! shim, clr.dll loading mscorlib and running `Main`, whose return value
//! is the process's exit code.
//!
//! The .NET Framework is not distributed with OTW. Unpack Microsoft's
//! offline installer (`ndp48-x86-x64-allos-enu.exe`) into a test drive C:
//! (`WINDOWS\Microsoft.NET\Framework64\v4.0.30319`, `WINDOWS\Microsoft.NET\
//! assembly`, the runtime's `*_clr0400.dll` in `WINDOWS\SYSTEM32`), put
//! the program at `C:\apps\hello\hello.exe` (with its `.config`), and name
//! the drive's folder in `OTW_NETFX48_C` (or keep it at
//! `binaries/apps/netfx48/C` or `~/otw-netfx48/C`). The program is:
//!
//! ```csharp
//! static int Main() {
//!     Console.WriteLine($"Hello from .NET Framework {Environment.Version} on {IntPtr.Size * 8}-bit");
//!     return 42;
//! }
//! ```

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{console, SharedState},
};

fn drive() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join("otw-netfx48/C"));
    let found = std::env::var_os("OTW_NETFX48_C")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/netfx48/C")])
        .chain(home)
        .find(|dir| dir.join("WINDOWS/Microsoft.NET/Framework64/v4.0.30319/clr.dll").is_file() && dir.join("apps/hello/hello.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: no drive C: with the .NET Framework 4.8 and apps\\hello\\hello.exe");
    }
    found
}

#[test]
#[ignore = "needs the genuine .NET Framework 4.8 on a test drive; `make test-real`"]
fn a_net_framework_console_program_prints_and_returns_its_exit_code() {
    let Some(drive) = drive() else {
        return;
    };
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = otw_vm::win32::kobj::with(|k| k.new_pid(0, false));
    shared.borrow_mut().pid = pid;
    NestedLauncher::new().install(&shared);
    let id = console::with(|s| {
        let id = s.create("test");
        s.attach(pid, id);
        id
    });
    let vm = Vm::from_drive(b"C:\\apps\\hello\\hello.exe", b"hello.exe", shared).expect("loads");
    // Main's return value.
    assert_eq!(vm.run().expect("runs").exit_code, 42);
    let text: String = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect::<Vec<_>>().join("\n")
    });
    assert!(text.contains("Hello from .NET Framework 4.0.30319.42000 on 64-bit"), "{text}");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
