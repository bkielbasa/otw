//! OpenGL ES through Firefox's ANGLE (#64): binaries/guests/ANGLE.EXE
//! (scripts/guests/angle.c) loads libEGL.dll and libGLESv2.dll from its
//! folder, draws a coloured triangle and a textured quad into a pbuffer
//! and checks the pixels with glReadPixels. ANGLE turns the GLSL ES into
//! HLSL and compiles it with D3DCompile (OTW's d3dcompiler), then draws
//! with OTW's Direct3D 11 device. The program ends with 0, or the number
//! of the step that failed (see angle.c).
//!
//! What it took besides the compiler: IDXGIResource on textures (ANGLE's
//! pbuffer takes its share handle), GetModuleHandleExA, and a
//! GetLogicalProcessorInformationEx that reports a processor (with none,
//! std::thread::hardware_concurrency() was 0 and ANGLE's worker pool
//! never started the thread its shader compiles waited on).
//!
//! ANGLE is not distributed with OTW. Put Firefox's program folder (win64)
//! in `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`, to run this test.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};

#[path = "common/drive.rs"]
mod drive;

fn firefox() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/Mozilla Firefox"), root.join("Mozilla Firefox")])
        .find(|dir| dir.join("libGLESv2.dll").is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox's program folder is not present");
    }
    found
}

#[test]
#[ignore = "runs Firefox's ANGLE for about a minute; `make test-real`"]
fn angle_draws_through_d3dcompile_and_the_d3d11_device() {
    let Some(folder) = firefox() else {
        return;
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // A drive C: of the process's own (not the user's ~/.otw/C), removed
    // as the process exits, whether or not the test passed (#226).
    let drive = drive::own("angle");
    let dir = drive.join("ANGLE");
    fs::create_dir_all(&dir).unwrap();
    fs::copy(root.join("binaries/guests/ANGLE.EXE"), dir.join("ANGLE.EXE")).unwrap();
    // ANGLE, the mozglue.dll both import, and the C++ runtime.
    for dll in ["libEGL.dll", "libGLESv2.dll", "mozglue.dll", "vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"] {
        fs::copy(folder.join(dll), dir.join(dll)).unwrap_or_else(|e| panic!("{dll}: {e}"));
    }
    let output = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(dir.join("ANGLE.EXE"))
        .env("OTW_DRIVE_C", drive)
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_HOST_CLIPBOARD", "0")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stdout.contains("guest exited with status 0x00000000"),
        "ANGLE.EXE failed (its status is the step, see scripts/guests/angle.c):\n{stdout}\n{}",
        stderr.lines().filter(|l| !l.starts_with("[module]")).take(60).collect::<Vec<_>>().join("\n")
    );
}
