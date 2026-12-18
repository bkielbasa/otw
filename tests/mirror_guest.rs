//! Mirrored device contexts (#805), in the headless runner: `MIRROR.EXE`
//! and `MIRROR32.EXE` (scripts/guests/mirror.c, built by
//! scripts/build-mirror-guest.sh) draw on a SetLayout(LAYOUT_RTL) memory
//! DC and a WS_EX_LAYOUTRTL window's DC and read the pixels back: x is
//! mirrored in the DC's width, rectangles and clipping are the mirror
//! image, BitBlt and StretchBlt reflect the picture unless
//! LAYOUT_BITMAPORIENTATIONPRESERVED, text is drawn left to right where
//! the mirrored run lies, a child inherits WS_EX_LAYOUTRTL, and
//! Uniscribe's SSA_LAYOUTRTL turns SSA_RTL's meaning round. The picture
//! it saves (MIRROR.BMP) is copied to CARGO_TARGET_TMPDIR to look at.
//! Exit code: the number of failed checks; each prints a FAIL line.

#[path = "common/test_dir.rs"]
mod test_dir;

const MIRROR_EXE: &[u8] = include_bytes!("../binaries/guests/MIRROR.EXE");
const MIRROR32_EXE: &[u8] = include_bytes!("../binaries/guests/MIRROR32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn mirrored_dcs_draw_the_mirror_image() {
    for (exe, bytes, pointer) in [("MIRROR.EXE", MIRROR_EXE, 8), ("MIRROR32.EXE", MIRROR32_EXE, 4)] {
        let drive = test_dir::TestDir::new(&format!("mirror-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env_remove("OTW_STUB_MISSING")
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm starts");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        println!("{exe}:\n{stdout}\n{}", String::from_utf8_lossy(&output.stderr));
        let picture = drive.join("OTW").join("MIRROR.BMP");
        if picture.exists() {
            let kept = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{exe}.BMP"));
            let _ = std::fs::copy(&picture, &kept);
            println!("picture: {}", kept.display());
        }
        assert!(stdout.contains(&format!("pointer size {pointer}")), "{exe} ran:\n{stdout}");
        for want in [
            "SetLayout old 0, GetLayout 1, GetMapMode 8",
            "LPtoDP (0,0) (5,1): (199,0) (194,1)",
            "SetPixel(0, 0): row 0 inked 199-199",
            "LineTo 0..20: row 2 inked 180-199",
            "FillRect [10, 40): row 5 inked 160-189",
            "Rectangle [50, 90): row 15 inked 110-149",
            "BitBlt to logical 0: device 196.. 000000 0000ff 00ff00 ff0000",
            "LAYOUT_BITMAPORIENTATIONPRESERVED: device 196.. ff0000 00ff00 0000ff 000000",
            "GetClipBox after IntersectClipRect [0, 30): 0 84 30 90",
            "FillRect clipped to [0, 30): row 86 inked 170-199",
            "Arial: mirrored text is the unmirrored picture at the mirrored place: 1",
            "System: mirrored text is the unmirrored picture at the mirrored place: 1",
            "child ex style LAYOUTRTL 1, child of a plain parent 0",
            "GetDC of a WS_EX_LAYOUTRTL window: layout 1",
            "WM_PAINT: BeginPaint's DC layout 1",
            "ScriptStringOut on a mirrored DC draws the unmirrored picture: 1",
        ] {
            assert!(stdout.contains(want), "{exe}: no {want:?}:\n{stdout}");
        }
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains("checks, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
