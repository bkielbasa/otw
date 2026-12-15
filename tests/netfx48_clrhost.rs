//! A native program that starts the .NET Framework 4 runtime itself
//! through MSCOREE's hosting API (#444): `CLRCreateInstance`,
//! `ICLRMetaHost::GetRuntime`, `ICLRRuntimeInfo::GetInterface` for an
//! `ICLRRuntimeHost`, `Start` and `ExecuteInDefaultAppDomain`, which runs
//! `static int Greeter.Run(string)` from an assembly beside it. OTW's
//! MSCOREE hands `CLRCreateInstance` to the framework's own shim
//! (`mscoreei.dll`, `mscoree::forwarded`), whose runtime is the one of the
//! host's width.
//!
//! The drive is `tests/netfx48_hello32.rs`'s (both runtimes, the 32-bit
//! `*_clr0400.dll` in `SysWOW64`), with `scripts/build-clrhost-guest.sh`'s
//! output: `x64\*` in `C:\apps\clrhost64`, `x86\*` in `C:\apps\clrhost32`.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::{console, SharedState},
};

const HOSTS: [(&str, u32); 2] = [("clrhost64", 64), ("clrhost32", 32)];

fn drive() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join("otw-netfx48/C"));
    let found = std::env::var_os("OTW_NETFX48_C")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/netfx48/C")])
        .chain(home)
        .find(|dir| {
            dir.join("WINDOWS/Microsoft.NET/Framework64/v4.0.30319/clr.dll").is_file()
                && dir.join("WINDOWS/Microsoft.NET/Framework/v4.0.30319/clr.dll").is_file()
                && dir.join("WINDOWS/SysWOW64/msvcr120_clr0400.dll").is_file()
                && HOSTS.iter().all(|(name, _)| dir.join(format!("apps/{name}/CLRHOST.EXE")).is_file() && dir.join(format!("apps/{name}/Greeter.dll")).is_file())
        });
    if found.is_none() {
        eprintln!("skipping: no drive C: with the .NET Framework 4.8 (both widths) and apps\\clrhost32, apps\\clrhost64");
    }
    found
}

/// Run `C:\apps\NAME\CLRHOST.EXE`: its exit code and what it printed.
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
    let path = format!("C:\\apps\\{name}\\CLRHOST.EXE");
    let vm = Vm::from_drive(path.as_bytes(), b"CLRHOST.EXE", shared).expect("loads");
    let code = vm.run().expect("runs").exit_code;
    let text: String = console::with(|s| {
        let screen = s.consoles[&id].screen();
        (0..screen.cursor.1 + 1).map(|y| screen.line_text(y)).collect::<Vec<_>>().join("\n")
    });
    (code, text)
}

#[test]
#[ignore = "needs the genuine .NET Framework 4.8 on a test drive and CLRHOST.EXE; `make test-real`"]
fn a_native_host_runs_managed_code_through_the_hosting_api() {
    let Some(drive) = drive() else {
        return;
    };
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let only = std::env::var("OTW_CLRHOST").ok();
    for (name, bits) in HOSTS.into_iter().filter(|(name, _)| only.as_deref().is_none_or(|only| only == *name)) {
        let (code, text) = run(name);
        assert!(text.contains("runtime v4.0.30319"), "{name}: {text}");
        assert!(text.contains(&format!("Hello from a native host on .NET Framework 4.0.30319.42000, {bits}-bit")), "{name}: {text}");
        // What Run returned, through ExecuteInDefaultAppDomain.
        assert!(text.contains("Run returned 7"), "{name}: {text}");
        assert_eq!(code, 7, "{name}: {text}");
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
