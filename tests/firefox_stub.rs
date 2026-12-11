//! Firefox's stub installer, `Firefox Installer.exe` (what mozilla.org's
//! download button gives Windows users), runs its script to the end.
//!
//! It is a 7-Zip self-extractor that unpacks an NSIS installer,
//! `setup-stub.exe`, and runs it. That one shows its pages in the
//! WebBrowser control through Mozilla's NSIS WebBrowser plug-in: the
//! plug-in's DllMain sets URLMON's feature controls
//! (`CoInternetSetFeatureEnabled`), it makes the control with
//! `OleCreate(CLSID_WebBrowser)`, and while the page is up its message
//! loop waits alertably (`MsgWaitForMultipleObjectsEx(..,
//! MWMO_ALERTABLE)`) so that the waitable timers its script sets
//! (`SetWaitableTimer` with a completion routine) run the installation:
//! start the download (the InetBgDL plug-in, WinINet), look at it, start
//! the full installer.
//!
//! Here it has no network (its proxy is a port nothing listens on), so
//! the download fails; after its retries the stub says "It looks like
//! Firefox couldn't be installed", the box is answered OK (there is no
//! input), and it ends with exit code 0. (It used to wait for that box
//! forever, #142: its message loop never looked for the input its
//! self-extractor lent it, so the box thought input was still to come.)
//! The download itself,
//! through a proxy and TLS, is `firefox_stub_download.rs`. Before OTW had
//! URLMON's feature controls the
//! elevated `setup-stub.exe` ended at once ("Entry Point Not Found:
//! CoInternetSetFeatureEnabled"); without the control or the timers'
//! routines it would wait forever on an empty page.
//!
//! The installer is not distributed with OTW. Put `Firefox Installer.exe`
//! (https://download.mozilla.org/?product=firefox-stub&os=win&lang=en-US)
//! in the repository root or in `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const NAME: &str = "Firefox Installer.exe";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(NAME), root.join("binaries/apps").join(NAME)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
    }
    found
}

#[test]
#[ignore = "runs Firefox's stub installer (about a minute); `make test-real`"]
fn the_stub_installer_runs_its_script_to_the_end() {
    let Some(installer) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    let drive = std::env::temp_dir().join(format!("otw-firefox-stub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(&drive).unwrap();
    std::fs::copy(&installer, drive.join(NAME)).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    // No network: WinINet's requests go to a proxy that is not there and
    // fail at once, as they would offline.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let proxy = otw_vm::win32::netcfg::proxy::ProxySettings { enabled: true, server: Some(format!("127.0.0.1:{closed}")), ..Default::default() };
    proxy.save_user("HKEY_USERS\\.DEFAULT");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{NAME}");
    let command = format!("\"{program}\"");
    let vm = Vm::from_drive(program.as_bytes(), command.as_bytes(), shared.clone()).unwrap();
    let pid = shared.borrow().pid;
    let result = vm.run().expect("exits cleanly");
    assert_eq!(result.exit_code, 0);

    // The self-extractor started setup-stub.exe, and it ended normally:
    // not with an entry point not found, nor faulted.
    let children: Vec<(u32, Option<u32>)> = otw_vm::win32::kobj::with(|k| {
        k.processes.iter().filter(|(_, p)| p.parent == pid).map(|(&id, p)| (id, p.exit)).collect()
    });
    assert!(!children.is_empty(), "setup-stub.exe was not started");
    for (child, exit) in children {
        assert_eq!(exit, Some(0), "process {child:#x} ended with {exit:x?}");
    }
    let _ = std::fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
