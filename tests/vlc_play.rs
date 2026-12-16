//! VLC media player 3.0.24 plays a short video (#158): vlc.exe started
//! with a file, as Explorer starts it, plays it without crashing, and a
//! file cut short gives VLC's own error instead of an access violation.
//!
//! `tests/media/clip.mp4` is OTW's own 2-second clip (160x120 H.264 and
//! AAC, made with `ffmpeg -f lavfi -i testsrc=size=160x120:rate=15 -f lavfi
//! -i sine -t 2 -c:v libx264 -crf 40 -c:a aac -b:a 24k -movflags +faststart`).
//! The installer is not distributed with OTW: put `vlc-3.0.24-win64.exe` in
//! the repository root or `binaries/apps/` (or set OTW_VLC_SETUP).

#[path = "common/stubs.rs"]
mod stubs;

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const SETUP: &str = "vlc-3.0.24-win64.exe";

fn find(name: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("OTW_VLC_SETUP").map(PathBuf::from).filter(|path| path.is_file()) {
        return Some(path);
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(name), root.join("binaries/apps").join(name)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {name} is not present");
    }
    found
}

fn accounts(drive: &Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

/// Held while this process's drive C: is one test's: an installer run in
/// this process (as `install` runs VLC's) reads its drive from the
/// process's environment (`OTW_DRIVE_C`) at every file it opens, so while
/// one runs no other test of this file may point it elsewhere. Before it
/// (#168), the two tests installed at once and one installer went on on
/// the other test's drive: NSIS failed with exit code 2, or VLC, on a
/// drive left half installed, found no plugins or no libvlc.dll (#183).
static ON_DRIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `f` with `drive` as this process's drive C:, no other test's drive
/// set meanwhile.
fn on_drive<T>(drive: &Path, f: impl FnOnce() -> T) -> T {
    let _one = ON_DRIVE.lock().unwrap_or_else(|p| p.into_inner());
    std::env::set_var("OTW_DRIVE_C", drive);
    f()
}

/// Install VLC on `drive` (unless it already is there).
fn install(drive: &Path, setup: &Path) -> PathBuf {
    let install = drive.join("Program Files/VideoLAN/VLC");
    on_drive(drive, || {
        if install.join("plugins/plugins.dat").is_file() {
            return;
        }
        accounts(drive);
        std::env::set_var("OTW_HOST_CLIPBOARD", "0");
        std::env::set_var("OTW_USER", "admin");
        std::env::set_var("OTW_IDLE_EXIT", "10");
        fs::copy(setup, drive.join(SETUP)).unwrap();
        let shared = Rc::new(RefCell::new(SharedState::default()));
        NestedLauncher::new().install(&shared);
        let path = format!("C:\\{SETUP}");
        let vm = Vm::from_drive(path.as_bytes(), format!("{SETUP} /S").as_bytes(), shared).unwrap();
        assert_eq!(vm.run().expect("it exits cleanly").exit_code, 0, "the installer succeeds");
    });
    if let Err(missing) = installed(&install) {
        panic!("{missing}");
    }
    install
}

/// What VLC needs to start is in `install`: the program, its two
/// libraries and the plugin cache vlc-cache-gen.exe wrote; else what is
/// missing (#183: runs on a drive left half installed found "libvlc.dll
/// was not found", or "no plugins were found").
fn installed(install: &Path) -> Result<(), String> {
    for file in ["vlc.exe", "libvlc.dll", "libvlccore.dll", "plugins/plugins.dat"] {
        if !fs::metadata(install.join(file)).is_ok_and(|m| m.len() > 0) {
            return Err(format!("{file} is missing or empty in {}", install.display()));
        }
    }
    Ok(())
}

/// Run vlc.exe with `file` (a path on C:) in the headless runner for the
/// script `input`: whether it ended through the script, and its log.
fn play(drive: &Path, install: &Path, file: &str, name: &str, input: &str) -> (bool, String) {
    play_through(drive, install, "", file, name, input)
}

/// `play` with VLC's `options` (`--aout=waveout`, say) before the file.
fn play_through(drive: &Path, install: &Path, options: &str, file: &str, name: &str, input: &str) -> (bool, String) {
    let (ended, log, _) = play_with(drive, install, options, file, name, input, &[], Duration::from_secs(600));
    (ended, log)
}

/// `play`, with more variables in the runner's environment; also when
/// (from its start) the log first said a frame was shown (with
/// OTW_TRACE_GL_FRAMES).
#[allow(clippy::too_many_arguments)]
fn play_with(
    drive: &Path,
    install: &Path,
    options: &str,
    file: &str,
    name: &str,
    input: &str,
    env: &[(&str, &str)],
    limit: Duration,
) -> (bool, String, Option<Duration>) {
    if let Err(missing) = installed(install) {
        panic!("{missing}");
    }
    // A crash of an earlier run leaves a dump, and VLC would then start
    // with its "VLC media player just crashed" question.
    let _ = fs::remove_dir_all(drive.join("Users/admin/AppData/Roaming/vlc/crashdump"));
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.log"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(install.join("vlc.exe"))
        .arg("--args")
        // Verbose (`-vv`): the log says what VLC played with.
        .arg(format!("-vv {options} \"{file}\""))
        .env("OTW_DRIVE_C", drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_USER", "admin")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_DEBUG_WINDOWS", "1")
        .env("OTW_INPUT", input)
        .env_remove("OTW_IDLE_EXIT")
        .envs(env.iter().copied())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    let mut ended = None;
    let mut first_frame = None;
    let tracing = env.iter().any(|(name, _)| *name == "OTW_TRACE_GL_FRAMES");
    while started.elapsed() < limit && ended.is_none() {
        ended = child.try_wait().unwrap();
        if tracing && first_frame.is_none() && fs::read(&log).is_ok_and(|l| l.windows(25).any(|w| w == b"[gl frames] SwapBuffers 1")) {
            first_frame = Some(started.elapsed());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();
    eprintln!("{name}: {ended:?} after {:?}, first frame after {first_frame:?}; log {}", started.elapsed(), log.display());
    (ended.is_some_and(|status| status.success()), fs::read_to_string(&log).unwrap_or_default(), first_frame)
}

#[test]
#[ignore = "runs a real installer and VLC; `make test-real`"]
fn vlc_plays_a_short_clip_and_reports_a_broken_one() {
    let Some(setup) = find(SETUP) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(1800));
        eprintln!("did not finish in 30 minutes");
        std::process::exit(1);
    });
    let keep = std::env::var_os("OTW_TEST_DRIVE").map(PathBuf::from);
    let drive = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("otw-vlc-play-{}", std::process::id())));
    if keep.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
    fs::create_dir_all(&drive).unwrap();
    let install = install(&drive, &setup);
    let clip = fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/media/clip.mp4")).unwrap();
    let users = drive.join("Users/admin");
    fs::create_dir_all(&users).unwrap();
    fs::write(users.join("clip.mp4"), &clip).unwrap();
    fs::write(users.join("short.mp4"), &clip[..2048]).unwrap();

    let shot = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_play.ppm");
    let (ended, trace) = play(&drive, &install, "C:\\Users\\admin\\clip.mp4", "vlc_play", &format!("t 90; s {}; q", shot.display()));
    // The same clip through winmm's waveOut (#276): VLC opens the device
    // with CALLBACK_FUNCTION, so its buffers come back through the wave
    // callback thread (OTW_WaveCallbacks, #245).
    let wave_shot = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_play_waveout.ppm");
    let (wave_ended, wave_trace) = play_through(
        &drive,
        &install,
        "--aout=waveout",
        "C:\\Users\\admin\\clip.mp4",
        "vlc_play_waveout",
        &format!("t 90; s {}; q", wave_shot.display()),
    );
    let short_shot = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_play_short.ppm");
    let (short_ended, short_trace) =
        play(&drive, &install, "C:\\Users\\admin\\short.mp4", "vlc_play_short", &format!("t 90; s {}; q", short_shot.display()));
    if keep.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
    let log = |name: &str| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.log")).display().to_string();
    assert!(!trace.contains("unhandled exception"), "vlc.exe crashed playing the clip; see {}", log("vlc_play"));
    assert!(ended, "otw-vm did not end through the script; see {}", log("vlc_play"));
    // Decoded in software (OTW's Direct3D 11 has no video decoder: VLC
    // tries it and DXVA2 first) and shown (through GDI, or OpenGL where
    // it has the shaders VLC needs).
    assert!(trace.contains("Received first picture"), "no picture was decoded; see {}", log("vlc_play"));
    assert!(trace.contains("using vout display module"), "no video output opened; see {}", log("vlc_play"));
    assert!(trace.contains("EOF reached"), "the clip did not play to its end; see {}", log("vlc_play"));
    // The sound through WASAPI (#158: IAudioClient::Initialize answered
    // E_POINTER to every 64-bit program).
    assert!(trace.contains("using audio output module \"mmdevice\""), "no audio output; see {}", log("vlc_play"));
    assert!(!trace.contains("cannot initialize audio client"), "WASAPI refused the stream; see {}", log("vlc_play"));
    // Through waveOut (#276): no real-program test reached winmm's wave
    // output and its callback thread before.
    assert!(!wave_trace.contains("unhandled exception"), "vlc.exe crashed playing through waveOut; see {}", log("vlc_play_waveout"));
    assert!(wave_trace.contains("using audio output module \"waveout\""), "waveOut was not used; see {}", log("vlc_play_waveout"));
    assert!(wave_trace.contains("EOF reached"), "the clip did not play to its end through waveOut; see {}", log("vlc_play_waveout"));
    assert!(wave_ended, "otw-vm did not end through the script (waveOut); see {}", log("vlc_play_waveout"));
    // Cut short: VLC's own error (libvlccore's vlc_strerror_c indexes
    // msvcrt's `_sys_errlist`, which faulted when OTW did not export it).
    assert!(!short_trace.contains("unhandled exception"), "vlc.exe crashed on the file cut short; see {}", log("vlc_play_short"));
    assert!(short_trace.contains("Could not open"), "VLC gave no error for the file cut short; see {}", log("vlc_play_short"));
    assert!(short_ended, "otw-vm did not end through the script (short file); see {}", log("vlc_play_short"));
}

/// A clip like the user's (#161): H.264 High, 1920x1080, yuv420p, 30
/// frames a second, 4 Mbit/s, and AAC 44.1 kHz stereo, 6 seconds; made
/// with ffmpeg (`OTW_FFMPEG`, else `ffmpeg` on the PATH) when the test
/// runs, None (the test is skipped) without one.
fn clip_1080p() -> Option<PathBuf> {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("clip1080.mp4");
    if out.is_file() {
        return Some(out);
    }
    let ffmpeg = std::env::var_os("OTW_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let made = Command::new(&ffmpeg)
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=30", "-f", "lavfi", "-i"])
        .args(["sine=frequency=440:sample_rate=44100", "-t", "6", "-c:v", "libx264", "-profile:v", "high", "-pix_fmt", "yuv420p"])
        .args(["-b:v", "4M", "-c:a", "aac", "-ac", "2", "-movflags", "+faststart"])
        .arg(&out)
        .status();
    match made {
        Ok(status) if status.success() && out.is_file() => Some(out),
        _ => {
            eprintln!("skipping: no ffmpeg to make the 1080p clip (set OTW_FFMPEG)");
            None
        }
    }
}

#[test]
#[ignore = "runs a real installer and VLC; `make test-real`"]
fn vlc_plays_a_1080p_clip() {
    let Some(setup) = find(SETUP) else {
        return;
    };
    let Some(clip) = clip_1080p() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(1800));
        eprintln!("did not finish in 30 minutes");
        std::process::exit(1);
    });
    let keep = std::env::var_os("OTW_TEST_DRIVE").map(PathBuf::from);
    let drive = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("otw-vlc-1080-{}", std::process::id())));
    if keep.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
    fs::create_dir_all(&drive).unwrap();
    let install = install(&drive, &setup);
    let users = drive.join("Users/admin");
    fs::create_dir_all(&users).unwrap();
    fs::copy(&clip, users.join("clip1080.mp4")).unwrap();
    let shot = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_1080.ppm");
    let seconds: u64 = std::env::var("OTW_VLC_1080_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(90);
    let (ended, trace, first_frame) = play_with(
        &drive,
        &install,
        KEEP_EVERY_PICTURE,
        "C:\\Users\\admin\\clip1080.mp4",
        "vlc_1080",
        &format!("t {seconds}; s {}; q", shot.display()),
        // Each thread on a host thread of its own, so the program is told
        // of the host's processors and VLC decodes on several (#435).
        &[("OTW_TRACE_GL_FRAMES", "1"), ("OTW_PARALLEL_THREADS", "1")],
        Duration::from_secs(seconds + 60),
    );
    if keep.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
    let log = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("vlc_1080.log").display().to_string();
    let frames: Vec<&str> = trace.lines().filter(|l| l.starts_with("[gl frames] SwapBuffers")).collect();
    eprintln!("vlc_1080: {} frames shown; {:?}", frames.len(), frames.iter().take(5).collect::<Vec<_>>());
    assert!(!trace.contains("unhandled exception"), "vlc.exe crashed playing the 1080p clip; see {log}");
    assert!(trace.contains("Received first picture"), "no picture was decoded; see {log}");
    // Before #161 every frame's draw (a fragment program interpreted for
    // 2 million pixels) took 1 s here and 2.9 s on bare metal, with the
    // process's lock held, and the bare-metal desktop froze. Now a frame is
    // drawn in integers in about 0.1 s.
    let field = |line: &str, name: &str| -> Option<u64> {
        let at = line.find(name)? + name.len();
        line[at..].trim_start().split(' ').next()?.parse().ok()
    };
    let median = |mut v: Vec<u64>| -> u64 {
        v.sort_unstable();
        v.get(v.len() / 2).copied().unwrap_or(u64::MAX)
    };
    let draws = median(frames.iter().filter_map(|l| field(l, "draw")).collect());
    let gaps = median(frames.iter().skip(1).filter_map(|l| field(l, ";")).collect());
    let pictures = new_pictures(&frames);
    eprintln!("vlc_1080: first frame after {first_frame:?}; median draw {draws} us, median time between frames {gaps} us; {pictures} new pictures");
    let first_frame = first_frame.expect("a frame was shown");
    assert!(first_frame < Duration::from_secs(60), "the first frame came after {first_frame:?}; see {log}");
    // A swap is not a new picture: VLC shows its last one again every
    // 80 ms. Headless, its decoder runs emulated, and VLC drops what
    // comes too late. Told of one processor, it decoded H.264 on one
    // thread: 1 to 4 new pictures of the clip's 180 (#181). Told of the
    // host's (#435, eight at most), it makes a frame thread for each and
    // one more, six at most for H.264: on h13 6 threads, and 178 new
    // pictures.
    let threads: Option<u32> = trace
        .lines()
        .find_map(|l| l.split("allowing ").nth(1)?.split(" thread(s) for decoding").next()?.trim().parse().ok());
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    eprintln!("vlc_1080: the decoder allowed {threads:?} threads ({cpus} host CPUs)");
    if cpus > 1 {
        assert!(threads.is_some_and(|n| n > 1), "VLC decoded on {threads:?} threads with {cpus} CPUs; see {log}");
    }
    assert!(frames.len() >= 3, "{} frames shown; see {log}", frames.len());
    // Of the clip's 180, with the decoder on several threads (#529): on
    // a quiet h13 180, with 8 of its CPUs shared with 16 busy loops 148.
    let least = if cpus > 1 { 60 } else { 1 };
    let dropped = late_drops(&trace);
    eprintln!("vlc_1080: VLC dropped {dropped} late frames");
    assert!(pictures >= least, "{pictures} new pictures shown (at least {least}; VLC dropped {dropped} as late); see {log}");
    // The call: since #168 the thread comes off the CPU while its frame
    // is shaded (in bands on all the host's CPUs since #164: about 12 ms
    // a frame, 0.1 s on one CPU before), so a draw call
    // headless is the setup and putting the picture back, under 1 ms.
    assert!(draws < 500_000, "a frame's draw takes {draws} us; see {log}");
    // Frames keep reaching the screen (VLC drops the rest). Headless the
    // decoder, its code emulated, sets the pace (0.1-0.8 s a frame by the
    // build host's load): the draw itself is shaded in bands on the
    // host's CPUs (#164) in about 12 ms. On bare metal the clip shows at
    // about 12 frames a second (#164; #176 for the rest).
    assert!(gaps < 2_000_000, "{gaps} us between frames; see {log}");
    // To its end, and the script's `q` ends otw-vm. Before #168 VLC
    // redrew the frame every 80 ms, each draw took 100 ms in the call,
    // and on the hosted runner's one CPU for the process's threads its
    // decoder and input hardly ran: no EOF in 10 minutes, and the script
    // never went on. The thread now comes off the CPU while it shades.
    assert!(trace.contains("Decoder wait done"), "the input never stopped waiting for its decoders; see {log}");
    assert!(trace.contains("EOF reached"), "the clip did not play to its end; see {log}");
    assert!(trace.contains("[script] quit"), "the input script did not reach its `q`; see {log}");
    assert!(ended, "otw-vm did not end through the script; see {log}");
    // And VLC finished playing it (#181): its WASAPI output drains at the
    // end by sleeping for the delay of what it wrote. With the clock's QPC
    // position on another origin than QueryPerformanceCounter's, that
    // delay was seconds below zero, the sleep 49 days, and the input
    // waited for its decoders to the end of every run (10 times a second:
    // 499 times in a minute). Now the playlist ends with the clip (24
    // seconds at the quarter speed it is played at, #529).
    let drain_waits = trace.matches("waiting decoder fifos to empty").count();
    assert!(drain_waits < 100, "the input waited for its decoders {drain_waits} times; see {log}");
    assert!(trace.contains("main playlist debug: nothing to play"), "the playlist never ended; see {log}");
}

/// VLC's options for the 1080p clip (#529): played at a quarter of its
/// speed, and no picture dropped for being late but those VLC always
/// drops (5 seconds late). The emulated decoder needs about 4 of the
/// host's cores to keep up with 30 frames a second; with fewer free (a
/// full check: load 16 to 44 on 20 CPUs), every picture came late and
/// VLC dropped all but 1 to 3 of them, the measure then being the host's
/// load and not OTW's decoding. Slowed down 4 times it decodes them all
/// on a quiet host and 148 of 180 with 8 CPUs shared with 16 busy loops.
const KEEP_EVERY_PICTURE: &str = "--rate=0.25 --no-drop-late-frames --no-avcodec-hurry-up";

/// How many frames VLC said it dropped for being late: its avcodec
/// decoder skipping them (hurry-up, or 5 seconds late) and its video
/// output not showing them.
fn late_drops(trace: &str) -> usize {
    ["More than 11 late frames, dropping frame", "more than 5 seconds of late video", "picture is too late to be displayed"]
        .iter()
        .map(|said| trace.matches(said).count())
        .sum()
}

/// How many of the `[gl frames]` swap lines (OTW_TRACE_GL_FRAMES) show a
/// picture the one before did not: their `picture` hash (of the frame's
/// uploads) changes.
fn new_pictures(frames: &[&str]) -> usize {
    let mut last = None;
    frames
        .iter()
        .filter(|line| {
            let picture = line.rsplit_once("; picture ").map(|(_, p)| p.trim());
            let new = picture.is_some() && picture != last;
            last = picture;
            new
        })
        .count()
}

/// Swaps of the same picture count once (#181: VLC redraws its last
/// picture every 80 ms, and the swaps alone said 700 frames in a minute
/// where VLC showed one).
#[test]
fn a_picture_shown_again_is_not_a_new_one() {
    let line = |n: u32, picture: &str| format!("[gl frames] SwapBuffers {n}: upload 1 us, draw 1 us, clear 1 us, swap 1 us, other 1 us; 80000 us since the last; picture {picture}");
    let lines = [line(1, "00000000000000aa"), line(2, "00000000000000aa"), line(3, "00000000000000bb"), line(4, "00000000000000bb"), line(5, "00000000000000aa")];
    let frames: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(new_pictures(&frames), 3);
    assert_eq!(new_pictures(&[]), 0);
}

/// A folder of this test's own in the temporary directory, removed after.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("otw-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// While one test runs in this process on its drive C: (an installer, as
/// `install` runs VLC's), another test setting up its own drive waits:
/// what OTW opens on C: stays on the first test's drive to the end (#183).
#[test]
fn a_test_keeps_its_drive_while_another_sets_up_its_own() {
    let root = Scratch::new("vlc-drives");
    let drives: Vec<PathBuf> = ["a", "b"].iter().map(|name| root.0.join(name)).collect();
    let tests: Vec<_> = drives
        .iter()
        .cloned()
        .map(|drive| {
            std::thread::spawn(move || {
                on_drive(&drive, || {
                    for _ in 0..50 {
                        assert_eq!(otw_vm::win32::crt::drive_root(), drive, "C: moved to the other test's drive");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                })
            })
        })
        .collect();
    for test in tests {
        test.join().expect("each test's C: stays its own");
    }
}

/// What VLC says when it drops a late frame is counted, each way it says
/// it (#529); its other warnings are not.
#[test]
fn vlc_s_late_frame_drops_are_counted() {
    let trace = "[0000000000a2dd20] avcodec decoder warning: More than 11 late frames, dropping frame\n\
        [0000000000a2dd20] avcodec decoder error: more than 5 seconds of late video -> dropping frame (computer too slow ?)\n\
        [0000000000a64e50] main video output warning: picture is too late to be displayed (missing 36 ms)\n\
        [00000000008e3a30] main audio output warning: buffer too late (-79122 us): dropped\n\
        [0000000000a64e50] main video output warning: picture is too late to be displayed (missing 52 ms)\n";
    assert_eq!(late_drops(trace), 4);
    assert_eq!(late_drops("main decoder debug: Received first picture"), 0);
}

/// A drive VLC is only half installed on is told apart before VLC runs on
/// it: no libvlc.dll, an empty plugin cache (#183).
#[test]
fn a_half_installed_vlc_is_told_apart() {
    let root = Scratch::new("vlc-installed");
    let install = root.0.join("VLC");
    fs::create_dir_all(install.join("plugins")).unwrap();
    for file in ["vlc.exe", "libvlc.dll", "libvlccore.dll", "plugins/plugins.dat"] {
        fs::write(install.join(file), b"MZ").unwrap();
    }
    assert_eq!(installed(&install), Ok(()));
    fs::remove_file(install.join("libvlc.dll")).unwrap();
    assert!(installed(&install).unwrap_err().starts_with("libvlc.dll is missing"));
    fs::write(install.join("libvlc.dll"), b"MZ").unwrap();
    fs::write(install.join("plugins/plugins.dat"), b"").unwrap();
    assert!(installed(&install).unwrap_err().starts_with("plugins/plugins.dat is missing or empty"));
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
