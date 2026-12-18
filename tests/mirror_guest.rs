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
//!
//! Then mirrored windows (#811): a WS_EX_LAYOUTRTL form at (100, 100),
//! 300 x 200, whose button (x 10, 80 wide) the script clicks where
//! Windows shows it, at the form's right (350, 120), then its edit (330,
//! 160) and the form itself at (120, 280), which gets x 280 from its right
//! edge; MapWindowPoints and the rest; SetProcessDefaultLayout; an RTL
//! dialog (screenshot, Escape) and an MB_RTLREADING message box
//! (screenshot, Enter). The screenshots are copied to
//! CARGO_TARGET_TMPDIR too.
//! Exit code: the number of failed checks; each prints a FAIL line.

#[path = "common/test_dir.rs"]
mod test_dir;

const MIRROR_EXE: &[u8] = include_bytes!("../binaries/guests/MIRROR.EXE");

/// A PPM screenshot: its width and its pixels (0xRRGGBB).
fn read_ppm(path: &std::path::Path) -> (usize, Vec<u32>) {
    let bytes = std::fs::read(path).expect("the screenshot");
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..at]).into_owned());
    }
    let width: usize = fields[1].parse().unwrap();
    let pixels = bytes[at + 1..].chunks_exact(3).map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
    (width, pixels)
}
const MIRROR32_EXE: &[u8] = include_bytes!("../binaries/guests/MIRROR32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn mirrored_dcs_draw_the_mirror_image() {
    for (exe, bytes, pointer) in [("MIRROR.EXE", MIRROR_EXE, 8), ("MIRROR32.EXE", MIRROR32_EXE, 4)] {
        let drive = test_dir::TestDir::new(&format!("mirror-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        let shots = ["form", "dialog", "box"].map(|name| drive.join(format!("{name}.ppm")));
        let script = format!(
            "f MirrorForm 60; t 1; s {}; m 350 120; d; u; t 1; m 330 160; d; u; t 1; m 120 280; d; u; t 1; \
             f MirrorDialog 30; t 1; s {}; k 27; f MirrorBox 30; t 1; s {}; k 13; t 10",
            shots[0].display(),
            shots[1].display(),
            shots[2].display()
        );
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_INPUT", &script)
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
        for shot in &shots {
            if shot.exists() {
                let kept = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{exe}-{}", shot.file_name().unwrap().to_string_lossy()));
                let _ = std::fs::copy(shot, &kept);
                println!("screenshot: {}", kept.display());
            }
        }
        assert!(stdout.contains(&format!("pointer size {pointer}")), "{exe} ran:\n{stdout}");
        // The form's WM_PAINT fills its logical [0, 8) red: at its right.
        let (width, pixels) = read_ppm(&shots[0]);
        let at = |x: usize, y: usize| pixels[y * width + x];
        assert_eq!(at(396, 104), 0xFF0000, "{exe}: logical 0 at the form's right");
        assert_ne!(at(104, 104), 0xFF0000, "{exe}: not at its left");
        // The edit (logical [10, 130), the screen's [270, 390)) and the
        // label ([10, 110), the screen's [290, 390)) draw their text at
        // their right, not off it.
        let dark = |x0: usize, x1: usize, y0: usize, y1: usize| (x0..x1).flat_map(|x| (y0..y1).map(move |y| (x, y))).filter(|&(x, y)| at(x, y) & 0xFF < 0x40).count();
        assert!(dark(340, 386, 153, 169) > 20, "{exe}: the edit's text at its right");
        assert_eq!(dark(274, 320, 153, 169), 0, "{exe}: nothing at the edit's left");
        assert!(dark(340, 390, 192, 208) > 20, "{exe}: the label's text at its right");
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
            "button GetWindowRect: 310 110 390 134",
            "MapWindowPoints(NULL, form, rect, 2): 10 10 90 34, returned -400,-100",
            "MapWindowPoints one point (310,110): 90,10",
            "ClientToScreen (0,0): 400,100; ScreenToClient (380,105): 20,5",
            "ChildWindowFromPoint (15,15) button 1, (200,15) form 1; WindowFromPoint (350,120) button 1",
            "edit ex style LAYOUTRTL 1",
            "form: button clicks 1, edit focused 1, click at 280,180",
            "SetProcessDefaultLayout: layout 1, no parent 1, owned 0, after 0 0",
            "MB_RTLREADING | MB_RIGHT: seen 1, LAYOUTRTL 1, text SS_RIGHT 1, result 1",
            "RTL dialog: LAYOUTRTL 1, its button 1;",
        ] {
            assert!(stdout.contains(want), "{exe}: no {want:?}:\n{stdout}");
        }
        let failed: Vec<&str> = stdout.lines().filter(|l| l.starts_with("FAIL")).collect();
        assert!(failed.is_empty(), "{exe}: {failed:#?}");
        assert!(stdout.contains("checks, 0 failed"), "{exe} finished:\n{stdout}");
        assert_eq!(output.status.code(), Some(0), "{exe}");
    }
}
