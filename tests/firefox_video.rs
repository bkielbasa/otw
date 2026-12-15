//! Firefox plays a local VP8 WebM through its GPU process (#419).
//!
//! A `file:///C:/page.html` with `<video src="clip-vp8.webm" autoplay loop
//! muted>` inside a `border-radius: 80px; overflow: hidden` box, Firefox's
//! GPU process and hardware WebRender on (the setup of #380). The page sets
//! its title to `PLAYING WxH` when the video plays, or `ERR code` when it
//! fails; the test reads the title from the window list and checks the
//! screenshot: the test pattern's yellow bar where the video is, and the
//! box's rounded corner cut out of its black left stripe.
//!
//! #419 was reported as "the WebM fails with NS_ERROR_DOM_MEDIA_METADATA_ERR"
//! but that warning comes from another video: Firefox's graphics sanity
//! test plays `chrome://gfxsanity/content/videotest.mp4` (H.264, 1721
//! bytes), and OTW has no H.264 decoder (the WMF H.264 MFT is not
//! registered, 0x80040154; ffvpx does VP8/VP9/AV1, not H.264). The WebM is
//! demuxed in the content process and decoded by ffvpx in the RDD process.
//!
//! `tests/media/clip-vp8.webm` is OTW's own 2-second clip, made with
//! `ffmpeg -f lavfi -i testsrc=size=320x240:rate=15 -t 2 -c:v libvpx -b:v
//! 100k -an`. Firefox is not distributed with OTW: put its program folder
//! (win64) in `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`.

#[path = "common/drive.rs"]
mod drive;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

fn firefox() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/Mozilla Firefox"), root.join("Mozilla Firefox")])
        .find(|dir| dir.join("firefox.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox's program folder is not present");
    }
    found
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

const PAGE: &str = r#"<!doctype html><html><body style="margin:0;background:#fff">
<div style="margin:40px;width:320px;height:240px;border-radius:80px;overflow:hidden">
<video id=v src="clip-vp8.webm" autoplay loop muted style="display:block"></video></div>
<script>var v=document.getElementById('v');
v.addEventListener('error',()=>{document.title='ERR '+(v.error&&v.error.code)+' '+(v.error&&v.error.message)});
v.addEventListener('playing',()=>{document.title='PLAYING '+v.videoWidth+'x'+v.videoHeight});
</script></body></html>
"#;

/// The setup of #380: the GPU process composites with hardware WebRender
/// through DirectComposition (the program folder's defaults turn it off).
const PREFS: &str = r#"user_pref("layers.gpu-process.enabled", true);
user_pref("layers.acceleration.disabled", false);
user_pref("gfx.webrender.software", false);
user_pref("gfx.direct2d.disabled", false);
user_pref("gfx.webrender.compositor", true);
user_pref("gfx.webrender.layer-compositor", true);
"#;

/// A binary PPM (P6, 8-bit) as width, height and RGB bytes.
fn read_ppm(path: &Path) -> (usize, usize, Vec<u8>) {
    let data = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while data[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !data[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&data[start..at]).into_owned());
    }
    assert_eq!(fields[0], "P6");
    let (w, h) = (fields[1].parse().unwrap(), fields[2].parse().unwrap());
    (w, h, data[at + 1..].to_vec())
}

#[test]
#[ignore = "runs Firefox for about four minutes; `make test-real`"]
fn firefox_plays_a_local_webm_in_a_rounded_box() {
    let Some(folder) = firefox() else {
        return;
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let drive = drive::own("firefox-video");
    let program = drive.join("Program Files/Mozilla Firefox");
    copy_dir(&folder, &program);
    fs::create_dir_all(drive.join("profile")).unwrap();
    fs::write(drive.join("profile/user.js"), PREFS).unwrap();
    fs::write(drive.join("page.html"), PAGE).unwrap();
    fs::copy(root.join("tests/media/clip-vp8.webm"), drive.join("clip-vp8.webm")).unwrap();
    let tmp = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let shot = tmp.join("firefox_video.ppm");
    let log = tmp.join("firefox_video.log");
    let _ = fs::remove_file(&shot);

    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("firefox.exe"))
        .args(["--args", "-no-remote -profile C:\\profile file:///C:/page.html"])
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_ENV_MOZ_CRASHREPORTER_DISABLE", "1")
        .env("OTW_ENV_MOZ_LOG", "MediaDecoder:4,MediaDemuxer:4,PlatformDecoderModule:4")
        // The window list (with titles) goes to the log at the screenshot,
        // taken when a test build has long had the page up (about 150 s).
        .env("OTW_DEBUG_WINDOWS", "1")
        .env("OTW_INPUT", format!("t 240; s {}; q", shot.display()))
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = std::time::Instant::now();
    let mut ended = None;
    while started.elapsed() < Duration::from_secs(360) && ended.is_none() {
        ended = child.try_wait().unwrap();
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(ended.is_some(), "otw-vm did not end through the script; see {}", log.display());

    let trace = String::from_utf8_lossy(&fs::read(&log).unwrap()).into_owned();
    let title = trace
        .lines()
        .find(|l| l.starts_with("[window]") && l.contains("class=\"MozillaWindowClass\"") && l.contains("title=\"P"))
        .or_else(|| trace.lines().find(|l| l.starts_with("[window]") && l.contains("title=\"ERR")));
    assert!(
        title.is_some_and(|l| l.contains("title=\"PLAYING 320x240")),
        "the video did not play ({title:?}); see {}",
        log.display()
    );
    // The WebM's metadata was read, and ffvpx decoded it in the RDD process.
    assert!(trace.contains("Read metadata OK"), "WebMDemuxer did not read the metadata; see {}", log.display());

    let (w, h, rgb) = read_ppm(&shot);
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        (rgb[i], rgb[i + 1], rgb[i + 2])
    };
    let yellow = |(r, g, b): (u8, u8, u8)| r > 200 && g > 200 && b < 80;
    let white = |(r, g, b): (u8, u8, u8)| r > 230 && g > 230 && b > 230;
    let black = |(r, g, b): (u8, u8, u8)| r < 40 && g < 40 && b < 40;
    // The test pattern's yellow bar is the video's x 160..200: find the
    // box's top on the column through it (below the toolbars).
    let column = 40 + 180;
    let top = (60..h - 240).find(|&y| yellow(px(column, y))).unwrap_or_else(|| panic!("no video in {}", shot.display()));
    assert!(yellow(px(column, top + 60)), "{:?} at the yellow bar; see {}", px(column, top + 60), shot.display());
    // The pattern's left stripe (x 0..20) is black down the whole frame:
    // the rounded corner cuts it at the top, the middle stays.
    assert!(black(px(42, top + 120)), "{:?} at the left stripe; see {}", px(42, top + 120), shot.display());
    assert!(white(px(42, top + 2)), "{:?} in the rounded corner; see {}", px(42, top + 2), shot.display());
    assert!(white(px(42, top + 237)), "{:?} in the bottom corner; see {}", px(42, top + 237), shot.display());
}
